//! ページ内スクリプト（`page_script.js`）の呼び出しと、結果の型。
//!
//! スクリプトは「見えている候補要素を集めて JSON で返す」だけ。選択・伏字・判断は Rust 側（`select`・`snapshot`）で行う。
//! オプションは `Runtime.callFunctionOn` の引数（CDP の値）で渡し、スクリプトの文字列には埋め込まない。
//! `callFunctionOn` は実行文脈か objectId を要するため（`Runtime.enable` を呼ばない方針）、`document` の objectId を
//! 取って `this` に渡す。objectId は終わったら解放する。

use std::time::Duration;

use serde::{Deserialize, Serialize};
use serde_json::{Value, json};

use super::BrowserError;
use super::cancel::CancelSignal;
use super::page::{CdpPage, script_exception};

type Result<T> = std::result::Result<T, BrowserError>;

/// 埋め込んだページ内スクリプト（`function (opts) { ... }` の関数式）
pub const PAGE_SCRIPT: &str = include_str!("page_script.js");

/// 投稿ボタンをスクロールするときに、窓の端から空ける余白（px）の既定値。固定の下部バー・通知（高さ 100px 前後）に
/// 覆われず、本文欄と添付の枠も窓に残る大きさとして 160 にしている
pub const POST_BUTTON_MARGIN: u32 = 160;

const OBJECT_GROUP: &str = "plumivox-page-script";

/// 結果の JSON の版（スクリプトの `v`）
const RESULT_VERSION: u64 = 1;

/// スクリプトへ渡すオプション（既定値でよければ `Default`）
#[derive(Debug, Clone, Copy, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ScriptOptions {
    /// 返す候補の最大数（スクリプト側で 1〜1500 に丸める）
    pub limit: u32,
    /// 名前の最大文字数
    pub name_max: u32,
    /// 値の最大文字数（投稿欄の照合には大きめにする）
    pub value_max: u32,
    /// 集める前に、投稿欄の投稿ボタン（ちょうど 1 つのとき）を、窓の端から `scroll_margin` 以上離れるよう最小限スクロールする
    /// （下端が「窓の高さ − 余白」より下なら、その線に来るまで。窓の上に外れていれば、上端が余白分下に来るまで。余白の内側なら動かさない）。
    /// 長い本文と画像のプレビューで欄が縦に伸びても、ボタンが窓の外へ出て候補から消えないようにする。
    /// スクロールだけで、押しはしない。`post_tweet` の確認だけが使い、汎用操作は使わない
    pub scroll_post_button: bool,
    /// `scroll_post_button` の余白（px）。ボタンを窓の下端ぎりぎりへ寄せると、下端に固定された要素に覆われて押せなくなる
    /// （本物の X で `covered` になった）。余白を取れば、本文欄・添付の枠も窓に残りやすい
    pub scroll_margin: u32,
}

impl Default for ScriptOptions {
    fn default() -> Self {
        ScriptOptions {
            limit: 700,
            name_max: 1000,
            value_max: 600,
            scroll_post_button: false,
            scroll_margin: POST_BUTTON_MARGIN,
        }
    }
}

/// 投稿欄の投稿ボタン 1 つの上端・下端（ビューポート座標。`scroll_post_button` のときだけ返る。窓の外でも出る）
#[derive(Debug, Clone, Copy, Default, PartialEq, Deserialize, Serialize)]
pub struct ButtonSpan {
    pub top: f64,
    pub bottom: f64,
}

/// 矩形（ビューポート座標）
#[derive(Debug, Clone, Copy, Default, PartialEq, Deserialize, Serialize)]
pub struct Rect {
    pub x: f64,
    pub y: f64,
    pub w: f64,
    pub h: f64,
}

/// 点（ビューポート座標）
#[derive(Debug, Clone, Copy, Default, PartialEq, Deserialize, Serialize)]
pub struct Point {
    pub x: f64,
    pub y: f64,
}

/// 中心点で最前面にあった別の要素
#[derive(Debug, Clone, Default, PartialEq, Eq, Deserialize, Serialize)]
#[serde(default)]
pub struct CoveredBy {
    pub tag: String,
    pub testid: String,
    pub role: String,
}

/// 中心点を実際に押したとき当たる操作要素（最前面の要素から上へたどって最も近い、押せる要素）
///
/// JSON の形: `{tag, testid, role, name, inArticle, hrefHost, hrefPath, inDialog, inSheet, opaque}`。
/// `opaque` は iframe・shadow root の上で、本当の対象が読めないことを表す。
#[derive(Debug, Clone, Default, PartialEq, Eq, Deserialize, Serialize)]
#[serde(default, rename_all = "camelCase")]
pub struct HitTarget {
    pub tag: String,
    pub testid: String,
    pub role: String,
    pub name: String,
    pub in_article: bool,
    pub href_host: Option<String>,
    pub href_path: Option<String>,
    pub in_dialog: bool,
    pub in_sheet: bool,
    pub opaque: bool,
}

impl HitTarget {
    /// 候補と同じ要素を指すか（要素を見分ける項目が全部同じ）
    pub fn is_same_element(&self, c: &Candidate) -> bool {
        self.tag == c.tag
            && self.testid == c.testid
            && self.role == c.role
            && self.name == c.name
            && self.in_article == c.in_article
            && self.href_host == c.href_host
            && self.href_path == c.href_path
    }

    /// 判定用に、候補と同じ形へ写す（領域の印は元の候補のものを引き継ぐ）
    pub fn as_candidate(&self, base: &Candidate) -> Candidate {
        Candidate {
            tag: self.tag.clone(),
            testid: self.testid.clone(),
            role: self.role.clone(),
            name: self.name.clone(),
            in_article: self.in_article,
            href_host: self.href_host.clone(),
            href_path: self.href_path.clone(),
            in_dialog: self.in_dialog || base.in_dialog,
            in_sheet: self.in_sheet || base.in_sheet,
            in_alert: base.in_alert,
            in_composer: base.in_composer,
            ..Candidate::default()
        }
    }

    /// テスト用: 候補そのものを指す当たり判定
    #[cfg(test)]
    pub fn mirror(c: &Candidate) -> HitTarget {
        HitTarget {
            tag: c.tag.clone(),
            testid: c.testid.clone(),
            role: c.role.clone(),
            name: c.name.clone(),
            in_article: c.in_article,
            href_host: c.href_host.clone(),
            href_path: c.href_path.clone(),
            in_dialog: c.in_dialog,
            in_sheet: c.in_sheet,
            opaque: false,
        }
    }
}

/// 候補要素 1 つ
#[derive(Debug, Clone, Default, PartialEq, Deserialize, Serialize)]
#[serde(default, rename_all = "camelCase")]
pub struct Candidate {
    /// 結果の中での通し番号
    pub idx: usize,
    pub tag: String,
    /// `data-testid`（無ければ空）
    pub testid: String,
    /// 明示の role 属性、無ければ暗黙の役割（無ければ空）
    pub role: String,
    /// アクセシブルな名前（article の中は aria-label だけ）
    pub name: String,
    /// 入力欄の値。password・チェック類・article の中は常に `None`
    pub value: Option<String>,
    /// 値の文字数（コードポイント。`value` が切られていても全体の長さ）
    pub value_length: usize,
    /// `input` の type（それ以外は空）
    pub input_type: String,
    /// リンクの URL のパス部分（クエリ・断片なし）。リンクでなければ `None`
    pub href_path: Option<String>,
    /// リンク先が現在のホストと違うときのホスト（http 以外はスキーム）。同じホストなら `None`
    pub href_host: Option<String>,
    pub disabled: bool,
    pub checked: Option<bool>,
    pub expanded: Option<bool>,
    pub selected: Option<bool>,
    pub focused: bool,
    /// 透明でなく描画されている
    pub visible: bool,
    pub rect: Rect,
    /// 見えている部分の中心（クリックする点）
    pub center: Point,
    /// 中心点の最前面がこの要素（か子孫）か
    pub hit: bool,
    /// `hit` が偽のとき、代わりに最前面にあった要素
    pub covered_by: Option<CoveredBy>,
    /// `hit` が真のとき、中心点で実際に当たる操作要素。取れなければ `None`（押さない）
    pub hit_target: Option<HitTarget>,
    /// 中に article（投稿）を含む要素（名前は aria-label だけ。項目にも押す対象にもしない）
    pub contains_article: bool,
    pub in_article: bool,
    /// 属する article の投稿者（`@name`）。article 自身にも付く
    pub author: Option<String>,
    pub in_dialog: bool,
    pub in_alert: bool,
    pub in_sheet: bool,
    /// 投稿欄（投稿ボタンと同じ領域）の中か
    pub in_composer: bool,
    /// 添付した画像の入れ物（`data-testid="attachments"`）の中か
    pub in_attachments: bool,
}

/// ページ自身の情報
#[derive(Debug, Clone, Default, PartialEq, Eq, Deserialize, Serialize)]
#[serde(default)]
pub struct PageInfo {
    pub host: String,
    /// パスだけ（クエリ・断片なし）
    pub path: String,
    pub width: u32,
    pub height: u32,
    pub ready: String,
}

/// スクリプトの戻り値
#[derive(Debug, Clone, Default, PartialEq, Deserialize, Serialize)]
#[serde(default)]
pub struct PageView {
    pub page: PageInfo,
    /// 上限で打ち切ったか
    pub truncated: bool,
    /// 投稿欄の中の投稿ボタンの位置（`scroll_post_button` のときだけ。窓の外のボタンも含む。理由の切り分け用）
    #[serde(rename = "postButtons")]
    pub post_buttons: Vec<ButtonSpan>,
    pub candidates: Vec<Candidate>,
}

/// 候補を集める。ページ側の例外は `JavaScript` エラー
pub fn collect(page: &CdpPage, options: &ScriptOptions, cancel: &CancelSignal) -> Result<PageView> {
    parse_result(call_script(page, options, cancel)?)
}

/// 押す直前に、1 点の当たり判定だけを取り直す（`None` は点の上に何も無い）
pub fn probe_hit_target(
    page: &CdpPage,
    point: Point,
    cancel: &CancelSignal,
) -> Result<Option<HitTarget>> {
    let response = call_script(page, &json!({ "probe": point }), cancel)?;
    parse_probe(response)
}

/// `callFunctionOn` の応答（探りの結果）を読む
pub fn parse_probe(mut response: Value) -> Result<Option<HitTarget>> {
    if let Some(err) = script_exception(&response) {
        return Err(err);
    }
    let value = response
        .get_mut("result")
        .and_then(|r| r.get_mut("value"))
        .map(Value::take)
        .unwrap_or(Value::Null);
    if value.get("v").and_then(Value::as_u64) != Some(RESULT_VERSION) {
        return Err(BrowserError::JavaScript(
            "the page script returned an unexpected result".to_string(),
        ));
    }
    serde_json::from_value(value.get("hitTarget").cloned().unwrap_or(Value::Null)).map_err(|_| {
        BrowserError::JavaScript("the page script returned an unreadable result".to_string())
    })
}

/// ページ内スクリプトを 1 回呼び、`callFunctionOn` の応答をそのまま返す
fn call_script(page: &CdpPage, options: &impl Serialize, cancel: &CancelSignal) -> Result<Value> {
    let document = page.send(
        "Runtime.evaluate",
        Some(json!({
            "expression": "document",
            "returnByValue": false,
            "awaitPromise": false,
            "userGesture": false,
            "objectGroup": OBJECT_GROUP,
        })),
        Duration::from_secs(20),
        cancel,
    )?;
    let object_id = document
        .get("result")
        .and_then(|r| r.get("objectId"))
        .and_then(Value::as_str)
        .map(str::to_string);
    let Some(object_id) = object_id else {
        return Err(BrowserError::Cdp(
            "the document object was not returned".to_string(),
        ));
    };
    let called = page.send(
        "Runtime.callFunctionOn",
        Some(json!({
            "functionDeclaration": PAGE_SCRIPT,
            "objectId": object_id,
            "arguments": [{ "value": options }],
            "returnByValue": true,
            "awaitPromise": false,
            "userGesture": false,
            "objectGroup": OBJECT_GROUP,
        })),
        Duration::from_secs(20),
        cancel,
    );
    // 解放の失敗は結果に影響しない（取消中でも解放だけは試みる）
    let _ = page.send(
        "Runtime.releaseObjectGroup",
        Some(json!({ "objectGroup": OBJECT_GROUP })),
        Duration::from_secs(5),
        &CancelSignal::never(),
    );
    called
}

/// `callFunctionOn` の応答を `PageView` に読む（例外・形の違い・版の違いはエラー）
pub fn parse_result(mut response: Value) -> Result<PageView> {
    if let Some(err) = script_exception(&response) {
        return Err(err);
    }
    let value = response
        .get_mut("result")
        .and_then(|r| r.get_mut("value"))
        .map(Value::take)
        .unwrap_or(Value::Null);
    if value.get("v").and_then(Value::as_u64) != Some(RESULT_VERSION) {
        return Err(BrowserError::JavaScript(
            "the page script returned an unexpected result".to_string(),
        ));
    }
    serde_json::from_value(value).map_err(|_| {
        BrowserError::JavaScript("the page script returned an unreadable result".to_string())
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::browser::cdp::CdpClient;
    use crate::browser::launcher::{ChromeLaunchOptions, launch_or_attach};
    use crate::browser::page::CdpPage;
    use crate::browser::select::{self, Forbidden};

    const FIXTURE: &str = r##"<!doctype html><meta charset="utf-8">
<style>body{margin:0} .tall{height:1500px;position:relative;border:1px solid #888}
.bar{position:absolute;left:0;right:0;bottom:0;height:60px}
.big{display:block;width:100%;height:100px}</style>
<body>
<div data-testid="cellInnerDiv" id="cell">
  <article data-testid="tweet" id="post1">
    <div data-testid="User-Name"><a href="/alice">alice</a></div>
    <div data-testid="tweetText">SECRETBODY one two three</div>
    <button data-testid="like" role="button" aria-label="Like" class="big">like</button>
  </article>
</div>
<div role="dialog" id="dlg">
  <article data-testid="tweet"><div data-testid="tweetText">SECRETBODY in dialog</div></article>
  <button aria-label="Close" id="closeBtn" style="width:90px;height:30px">x</button>
  <button aria-label="Turn on notifications" id="notifBtn" style="width:90px;height:30px">y</button>
</div>
<div role="link" data-testid="wrapLink" id="wrapLink" style="display:block;width:240px;height:40px"><button aria-label="Inner" data-testid="inner" style="width:100%;height:100%"></button></div>
<div role="button" data-testid="frameWrap" id="frameWrap" aria-label="Frame wrap" style="width:240px;height:60px"><iframe srcdoc="<button style='width:200px;height:50px'>inner</button>" style="width:240px;height:60px;border:0"></iframe></div>
<div role="button" data-testid="shadowWrap" id="shadowWrap" aria-label="Shadow wrap" style="width:240px;height:40px"></div>
<dialog open style="position:static"><button aria-label="Confirm order" style="width:120px;height:30px">ok</button><button aria-label="Cancel" style="width:90px;height:30px">c</button></dialog>
<div role="menu"><div role="menuitemradio" style="width:200px;height:30px">Latest first</div></div>
<button aria-label="Help" id="help" style="width:90px;height:30px">?</button>
<div data-testid="tweetTextarea_0" id="composerEmpty" contenteditable="true" role="textbox" style="width:300px;height:60px"><div data-contents="true"><div data-block="true"><br data-text="true"></div></div></div>
<div data-testid="tweetTextarea_0" id="composerFilled" contenteditable="true" role="textbox" style="width:300px;height:60px"><div data-contents="true"><div data-block="true"><span data-text="true">abc</span></div></div></div>
<div class="tall" id="tall"><article data-testid="tweet" style="height:100%"><div data-testid="tweetText">SECRETBODY tall</div>
<div role="group" class="bar"><button data-testid="like" role="button" aria-label="Like" style="width:100%;height:100%">like</button></div></article></div>
<script>
document.getElementById("shadowWrap").attachShadow({mode:"open"}).innerHTML="<button style='width:240px;height:40px'>s</button>";
</script>
</body>"##;

    /// 本物の Chrome で、手元の HTML だけを開いて当たり判定・名前・拒否を確かめる（x.com へは接続しない）。
    /// `PLUMIVOX_BROWSER_TEST_CHROME` に chrome.exe のパスを入れて、
    /// `cargo test --locked --lib real_chrome_ -- --ignored --nocapture`（3件）で実行する
    #[test]
    #[ignore = "needs a real Chrome (PLUMIVOX_BROWSER_TEST_CHROME)"]
    fn real_chrome_page_script() {
        with_real_chrome("s9a", FIXTURE, inspect);
    }

    /// 本文と大きい画像のプレビューで投稿欄が窓より高いとき、投稿ボタンを窓へ寄せても、
    /// 投稿欄（本文の照合に使う）が窓の外へ押し出されない
    #[test]
    #[ignore = "needs a real Chrome (PLUMIVOX_BROWSER_TEST_CHROME)"]
    fn real_chrome_post_button_scroll_keeps_composer() {
        with_real_chrome("s9b", TALL_COMPOSER_FIXTURE, inspect_tall_composer);
    }

    const TALL_COMPOSER_FIXTURE: &str = r##"<!doctype html><meta charset="utf-8">
<style>body{margin:0}</style>
<div style="height:120px"></div>
<div id="root">
<div data-testid="tweetTextarea_0" role="textbox" contenteditable="true" style="height:220px;border:1px solid #888">text</div>
<div data-testid="attachments" style="height:900px"><div role="group" style="height:880px;background:#ccc"></div></div>
<button data-testid="tweetButtonInline" style="height:36px">Post</button>
</div>
<div style="height:600px"></div>"##;

    fn inspect_tall_composer(page: &CdpPage, cancel: &CancelSignal) {
        let options = ScriptOptions {
            scroll_post_button: true,
            ..ScriptOptions::default()
        };
        let view = collect(page, &options, cancel).unwrap();
        let composer = view
            .candidates
            .iter()
            .filter(|c| c.testid == "tweetTextarea_0")
            .count();
        let button = view
            .candidates
            .iter()
            .filter(|c| c.testid == "tweetButtonInline")
            .count();
        assert_eq!((composer, button), (1, 1), "{:?}", view.candidates);
        let composer = view
            .candidates
            .iter()
            .find(|c| c.testid == "tweetTextarea_0")
            .unwrap();
        // 本文は照合に使えるが、窓の外なので押す対象にはならない
        assert_eq!(composer.value.as_deref(), Some("text"), "{composer:?}");
        assert!(
            !composer.hit && composer.rect.y + composer.rect.h <= 0.0,
            "{composer:?}"
        );
        assert!(select::check_click(composer).is_err(), "{composer:?}");
        // 寄せない収集（通常の読み取り）では、これまでどおり窓の外の要素は出ない
        let plain = collect(page, &ScriptOptions::default(), cancel).unwrap();
        assert!(
            plain
                .candidates
                .iter()
                .all(|c| c.testid != "tweetTextarea_0"),
            "{:?}",
            plain.candidates
        );
    }

    /// testid の無い X の画面と同じ構造: 主メニュー・投稿欄・投稿ボタンだけを、もう一方の画面の testid で返す
    #[test]
    #[ignore = "needs a real Chrome (PLUMIVOX_BROWSER_TEST_CHROME)"]
    fn real_chrome_untagged_screen_is_recognised() {
        with_real_chrome("s9c", UNTAGGED_FIXTURE, inspect_untagged);
    }

    /// `<base>` は、リンクを本物と同じ x.com のパスとして解決させる（`file:` のままだとパスが取れない。読み込みは起きない）
    const UNTAGGED_FIXTURE: &str = r##"<!doctype html><meta charset="utf-8"><base href="https://x.com/">
<style>body{margin:0} a,button{display:inline-block;min-width:36px;height:30px}</style>
<div data-rail-overflow=""><nav aria-label="Main menu" id="menu">
<a href="/home" aria-label="Home">h</a><a href="/explore" aria-label="Search">e</a>
<a href="/notifications" aria-label="Notifications">n</a><a href="/i/premium" aria-label="Premium">p</a>
<a href="/compose/articles" aria-label="Articles">a</a><a href="/alice_1" aria-label="Profile" id="me">me</a>
<button aria-label="More" aria-haspopup="menu">m</button></nav>
<a href="/compose/post" id="sidebar-compose-post" aria-label="Post">+</a></div>
<main><form><div data-composer="v1" id="composer"><a href="/alice_1">x</a>
<textarea aria-label="What's happening?" style="width:300px;height:28px"></textarea>
<button type="button" data-slot="xds-button" aria-label="Add media">i</button><input type="file" multiple style="width:1px;height:1px">
<button type="button" data-slot="xds-menu-trigger" aria-haspopup="menu" aria-label="Everyone can reply">r</button>
<button type="button" data-slot="xds-button" id="post" disabled><span>Go</span></button></div></form>
<article id="quoting"><a href="/bob"><span dir="ltr">Bob reposted</span></a><a href="/mallory">m</a><a href="/mallory"><span dir="ltr">@mallory</span></a>
<a href="/mallory/status/11">1h</a><article><a href="/carol"><span dir="ltr">@carol</span></a><a href="/carol/status/10">3h</a>
<div dir="auto" lang="en">quoted text</div></article></article>
<article><a href="/dave"><span dir="ltr">@dave</span></a><a href="/dave/status/12">2h</a>
<div dir="auto" lang="en">own text</div></article>
<article><a href="/frank"><span dir="ltr">@frank</span></a><a href="/frank/status/14">4h</a>
<div role="link"><div dir="auto" lang="en">quoted only</div></div></article>
<article style="position:absolute;top:5000px"><a href="/erin"><span dir="ltr">@erin</span></a><a href="/erin/status/13">1h</a>
<div dir="auto" lang="en">off screen text</div></article>
<div style="position:absolute;top:6000px" data-testid="placementTracking">
<div data-testid="cellInnerDiv"><article><a href="/ad/status/21">1h</a><div data-testid="placementTracking">video</div></article></div>
<div data-testid="cellInnerDiv"><div data-testid="placementTracking"><article><a href="/ad/status/22">1h</a></article></div></div>
<div data-testid="cellInnerDiv"><div data-testid="top-impression-pixel"></div><article><a href="/ad/status/23">1h</a></article></div></div></main>
<aside><a href="/bob" aria-label="Profile">bob</a></aside>"##;

    fn inspect_untagged(page: &CdpPage, cancel: &CancelSignal) {
        use crate::x::dom_timeline::ArticleText;
        let options = ScriptOptions {
            scroll_post_button: true,
            ..ScriptOptions::default()
        };
        let look = |change: &str| {
            page.evaluate(change, cancel).unwrap();
            collect(page, &options, cancel).unwrap()
        };
        let count =
            |view: &PageView, id: &str| view.candidates.iter().filter(|c| c.testid == id).count();
        let only = |view: &PageView, id: &str| {
            assert_eq!(count(view, id), 1, "{id}: {:?}", view.candidates);
            let found = view.candidates.iter().find(|c| c.testid == id);
            found.unwrap().clone()
        };

        let view = look("0");
        assert_eq!(only(&view, "AppTabBar_Profile_Link").name, "Profile");
        let button = only(&view, "tweetButtonInline");
        assert!(button.disabled && button.in_composer, "{button:?}");
        assert_eq!(view.post_buttons.len(), 1);

        let view = look(
            "document.querySelector('textarea').value='one\\n\\ntwo'; document.getElementById('post').disabled=false; 0",
        );
        let composer = only(&view, "tweetTextarea_0");
        assert_eq!(composer.value.as_deref(), Some("one\n\ntwo"));
        assert!(composer.in_composer && composer.hit, "{composer:?}");
        assert_eq!(select::check_hit_target(&composer).map(|_| ()), Ok(()));
        let button = only(&view, "tweetButtonInline");
        assert!(!button.disabled && button.hit, "{button:?}");
        assert_eq!(select::check_hit_target(&button).map(|_| ()), Ok(()));
        // 汎用操作からは、testid の無い投稿ボタンも押せない（名前の表に無い語でも、付けた testid で拒否する）
        assert!(select::check_click(&button).is_err(), "{button:?}");
        assert_eq!(count(&view, "attachments"), 0);

        // 添付のプレビューは数えられる
        let view = look(
            "var i=document.createElement('img');i.src=URL.createObjectURL(new Blob(['x']));i.style.cssText='width:40px;height:40px';document.getElementById('composer').append(i); 0",
        );
        assert!(only(&view, "attachments").in_attachments);

        // 投稿ボタンらしいものが2つなら両方を返し、呼び出し側の「ちょうど1つ」で止まる
        let view = look(
            "document.getElementById('composer').append(document.getElementById('post').cloneNode(true)); 0",
        );
        assert_eq!(count(&view, "tweetButtonInline"), 2);

        // 投稿者と本文は、入れ子の投稿のものと取り違えない（DOM 方式の予備が使う）
        let authors: Vec<_> = view
            .candidates
            .iter()
            .filter(|c| c.tag == "article")
            .map(|c| c.author.as_deref())
            .collect();
        assert_eq!(
            authors,
            [
                Some("@mallory"),
                Some("@carol"),
                Some("@dave"),
                Some("@frank")
            ]
        );
        // 本文は画面の外の article も返るので、候補とは順番でなく status の ID で突き合わせる
        let contents = crate::x::dom_timeline::read_texts(page, cancel).unwrap();
        // 広告の印: 動画の計測と、一覧全体の包み（21）は印にしない
        let ads: Vec<_> = contents.iter().map(|c| c.ad).collect();
        let none = [false; 6];
        assert_eq!(ads, [&none[..], &[true, true]].concat());
        let texts: Vec<_> = contents.iter().take(5).map(|c| &c.text).collect();
        assert_eq!(
            texts,
            [
                &ArticleText::Missing,
                &ArticleText::Nested,
                &ArticleText::Text("own text".into()),
                // 引用の枠の中の文は、この投稿の本文にしない
                &ArticleText::Missing,
                &ArticleText::Text("off screen text".into())
            ]
        );
        // 手元の HTML には自分のホストが無いので、x.com を同じホストとして扱う
        let mut candidates = view.candidates.clone();
        for c in &mut candidates {
            c.href_host.take_if(|host| host == "x.com");
        }
        let found = crate::x::dom_timeline::articles(&candidates);
        let posts = crate::x::dom_timeline::build_posts(&found, &contents);
        assert!(
            posts.iter().any(|p| p.id == "12" && p.text == "own text"),
            "{posts:?}"
        );

        // 主メニューにユーザー名の形のリンクが2つ・0個なら、本人のリンクを決めない（メニューの外からも選ばない）
        let view = look(
            "var a=document.getElementById('me').cloneNode(true);a.id='other';a.href='/bob';document.getElementById('menu').append(a); 0",
        );
        assert_eq!(count(&view, "AppTabBar_Profile_Link"), 0);
        let view = look(
            "document.getElementById('me').remove();document.getElementById('other').remove(); 0",
        );
        assert_eq!(count(&view, "AppTabBar_Profile_Link"), 0);

        // レート制限の画面は、画面そのものが案内のときだけ。投稿・トレンド・自己紹介の文にこの句があっても違う
        for (html, limited) in [
            ("Rate limit exceeded", true),
            ("<main><div><p>Rate limit exceeded.</p></div></main>", true),
            ("<main><article>Rate limit exceeded</article></main>", false),
            (
                "<main><p>posts</p></main><aside><p>Rate limit exceeded</p></aside>",
                false,
            ),
            (
                "<main><p data-testid='UserDescription'>Rate limit exceeded</p></main>",
                false,
            ),
            (
                "<main><p>No results for Rate limit exceeded</p></main>",
                false,
            ),
        ] {
            page.evaluate(&format!("document.body.innerHTML = {html:?}; 0"), cancel)
                .unwrap();
            let shown = page
                .evaluate(crate::x::read::RATE_LIMIT_PROBE, cancel)
                .unwrap();
            assert_eq!(shown, limited, "{html}");
        }
    }

    fn with_real_chrome(dir: &str, fixture: &str, inspect: fn(&CdpPage, &CancelSignal)) {
        let chrome = std::env::var_os("PLUMIVOX_BROWSER_TEST_CHROME").expect("chrome path");
        /// 途中の失敗（panic）でも一時フォルダーを片付ける（Chrome の終了が遅れたときのために少し待って再試行する）
        struct Cleanup(std::path::PathBuf);
        impl Drop for Cleanup {
            fn drop(&mut self) {
                for _ in 0..10 {
                    if std::fs::remove_dir_all(&self.0).is_ok() || !self.0.exists() {
                        return;
                    }
                    std::thread::sleep(Duration::from_millis(300));
                }
            }
        }
        let work = std::env::temp_dir().join(dir);
        let _cleanup = Cleanup(work.clone());
        std::fs::create_dir_all(&work).unwrap();
        let html = work.join("fixture.html");
        std::fs::write(&html, fixture).unwrap();
        let url = url::Url::from_file_path(&html).unwrap().to_string();
        let cancel = CancelSignal::never();
        let mut chrome = launch_or_attach(
            &ChromeLaunchOptions {
                chrome_path: chrome.into(),
                user_data_dir: work.join("profile"),
                headless: true,
            },
            &cancel,
        )
        .unwrap();
        let client = CdpClient::connect(chrome.browser_ws_url()).unwrap();
        let wait = Duration::from_secs(20);
        let created = client
            .send(
                "Target.createTarget",
                Some(json!({ "url": url })),
                None,
                wait,
            )
            .unwrap();
        let target_id = created["targetId"].as_str().unwrap().to_string();
        let attached = client
            .send(
                "Target.attachToTarget",
                Some(json!({ "targetId": target_id, "flatten": true })),
                None,
                wait,
            )
            .unwrap();
        let session = attached["sessionId"].as_str().unwrap().to_string();
        let page = CdpPage::new(client.clone(), session, target_id);
        page.enable(&cancel).unwrap();
        cancel.sleep(Duration::from_millis(1500)).unwrap();

        let outcome =
            std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| inspect(&page, &cancel)));
        let _ = client.send(
            "Target.closeTarget",
            Some(json!({ "targetId": page.target_id() })),
            None,
            wait,
        );
        chrome.close(Some(&client));
        if let Err(e) = outcome {
            std::panic::resume_unwind(e);
        }
    }

    fn inspect(page: &CdpPage, cancel: &CancelSignal) {
        let by = |view: &PageView, f: &dyn Fn(&Candidate) -> bool| -> Candidate {
            let found: Vec<&Candidate> = view.candidates.iter().filter(|c| f(c)).collect();
            assert_eq!(found.len(), 1, "expected exactly one candidate");
            found[0].clone()
        };
        let view = collect(page, &ScriptOptions::default(), cancel).unwrap();
        for c in &view.candidates {
            assert!(!c.name.contains("SECRET"), "body leaked: {c:?}");
            assert!(!c.value.as_deref().unwrap_or("").contains("SECRET"));
        }
        // 外側の枠（記事を含む）と、中心がいいねボタンの記事
        let cell = by(&view, &|c| c.testid == "cellInnerDiv");
        assert!(cell.contains_article && cell.name.is_empty(), "{cell:?}");
        assert_eq!(select::check_click(&cell), Err(Forbidden::Article));
        let post = by(&view, &|c| c.role == "article" && c.author.is_some());
        let hit = post.hit_target.clone().expect("article hit target");
        assert_eq!(
            (hit.tag.as_str(), hit.testid.as_str(), hit.in_article),
            ("button", "like", true)
        );
        assert_eq!(select::check_click(&post), Err(Forbidden::Article));
        // aria-labelledby の無いダイアログ（投稿を含む）の名前は空
        let dialog = by(&view, &|c| c.role == "dialog" && c.tag == "div");
        assert!(
            dialog.contains_article && dialog.name.is_empty(),
            "{dialog:?}"
        );
        // ダイアログの中: 閉じるだけ許す
        let close = by(&view, &|c| c.name == "Close");
        assert!(close.in_dialog);
        assert_eq!(select::check_click(&close), Ok(()));
        let notif = by(&view, &|c| c.name == "Turn on notifications");
        assert_eq!(select::check_click(&notif), Err(Forbidden::DialogButton));
        // ネイティブの <dialog> の中も同じ扱い
        let confirm = by(&view, &|c| c.name == "Confirm order");
        assert!(confirm.in_dialog);
        assert_eq!(select::check_click(&confirm), Err(Forbidden::DialogButton));
        let cancel_button = by(&view, &|c| c.name == "Cancel");
        assert!(cancel_button.in_dialog);
        assert_eq!(select::check_click(&cancel_button), Ok(()));
        // 選択式のメニューの項目も、表示の文字が名前になる
        let radio = by(&view, &|c| c.role == "menuitemradio");
        assert_eq!(radio.name, "Latest first");
        // リンクの中心に子のボタン、iframe、shadow root
        let wrap = by(&view, &|c| c.testid == "wrapLink");
        assert_eq!(
            wrap.hit_target.as_ref().map(|h| h.testid.as_str()),
            Some("inner")
        );
        assert_eq!(select::check_click(&wrap), Err(Forbidden::HitTarget));
        let frame = by(&view, &|c| c.testid == "frameWrap");
        assert!(
            frame.hit_target.as_ref().is_some_and(|h| h.opaque),
            "{frame:?}"
        );
        assert_eq!(select::check_click(&frame), Err(Forbidden::HitTarget));
        let shadow = by(&view, &|c| c.testid == "shadowWrap");
        assert!(
            shadow.hit_target.as_ref().is_some_and(|h| h.opaque),
            "{shadow:?}"
        );
        assert_eq!(select::check_click(&shadow), Err(Forbidden::HitTarget));
        // 普通のボタンは押せ、押す直前の取り直しも同じ要素になる
        let help = by(&view, &|c| c.name == "Help");
        assert_eq!(select::check_click(&help), Ok(()));
        let now = probe_hit_target(page, help.center, cancel).unwrap();
        assert_eq!(select::check_same_hit(&help, now.as_ref()), Ok(()));
        // 別の点を指せば同じ要素ではない
        let elsewhere = probe_hit_target(page, wrap.center, cancel).unwrap();
        assert_eq!(
            select::check_same_hit(&help, elsewhere.as_ref()),
            Err(Forbidden::HitTarget)
        );

        // X の投稿欄と同じ形（Draft.js 風の子孫を持つ contenteditable）: 空・入力済みの両方で、当たり判定が候補自身になる
        let composers: Vec<&Candidate> = view
            .candidates
            .iter()
            .filter(|c| c.testid == "tweetTextarea_0")
            .collect();
        assert_eq!(composers.len(), 2, "{composers:?}");
        for composer in composers {
            assert!(composer.hit, "{composer:?}");
            assert_eq!(select::check_hit_target(composer).map(|_| ()), Ok(()));
            assert!(!select::is_forbidden_testid(&composer.testid));
            assert_eq!(select::check_type(composer, "typed"), Ok(()));
        }

        // 記事の操作列だけが画面に残るスクロール位置
        page.evaluate("document.getElementById('tall').scrollIntoView(); window.scrollBy(0, 1500 - window.innerHeight + 30);", cancel)
            .unwrap();
        cancel.sleep(Duration::from_millis(300)).unwrap();
        let view = collect(page, &ScriptOptions::default(), cancel).unwrap();
        for c in &view.candidates {
            assert!(!c.name.contains("SECRET"), "body leaked: {c:?}");
        }
        let risky: Vec<&Candidate> = view
            .candidates
            .iter()
            .filter(|c| c.role == "article" || c.testid == "like")
            .collect();
        assert!(!risky.is_empty());
        for c in risky {
            assert!(
                select::check_click(c).is_err(),
                "must not be clickable: {c:?}"
            );
        }
        let text = crate::browser::snapshot::render_text(&crate::browser::snapshot::build(&view));
        assert!(!text.contains("SECRET"), "{text}");
        eprintln!(
            "real chrome fixture: {} candidates checked",
            view.candidates.len()
        );
    }
}
