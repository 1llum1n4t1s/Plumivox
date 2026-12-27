//! 読み取り手順（検索・プロフィール・フォロー中・投稿 ID 指定）。
//!
//! 1 回の呼び出しは `BrowserHost::with_page(.., Purpose::Read, ..)` の中で完結する。
//! ページ自身が出した GraphQL 要求の応答と、ページの HTML に埋め込まれた最初の結果（`NetworkObserver`）を読み、
//! スクロールで続きを出させる。
//! 製品が X の内部 API を直接呼ぶことはなく、要求ヘッダー・Cookie も読まない。
//! 応答本文が取れないときは、それまでに読めた応答の分だけを返し、1 件も無ければ、最初に見えている画面の分だけを DOM 方式
//! （`dom_timeline`）で返す（画面を送って続きを読むことはしない。cursor 付きの続きでは画面を使わない）。返す本文は信頼できない外部データ。
//!
//! 本人確認（`x::account_check`）は [`ReadContext::verify_account`] で受ける（`server` が必ず渡す）。
//! URL の組み立ては `x::urls` が正本。

use std::collections::{HashSet, VecDeque};
use std::sync::OnceLock;
use std::time::{Duration, Instant};

use chrono::{DateTime, SecondsFormat};
use regex::Regex;
use serde_json::{Value, json};

use crate::browser::BrowserError;
use crate::browser::cancel::CancelSignal;
use crate::browser::host::{BrowserHost, Purpose};
use crate::browser::network::{NetworkObserver, Observation};
use crate::browser::page::CdpPage;
use crate::browser::script::{self, Candidate, ScriptOptions};
use crate::browser::select::{self, Query, SelectError};
use crate::error::{AppError, Result};
use crate::x::account_check::reject_human_check;
use crate::x::cursor::{self, Binding, Boundary};
use crate::x::dom_timeline::{self, SeenAds};
use crate::x::interactive::{self, KeptTab};
use crate::x::listing::{self, Item, Plan, Tape};
use crate::x::timeline::{
    self, DETAIL_OPERATIONS, FOLLOWING_OPERATIONS, Order, PROFILE_OPERATIONS, Post,
    SEARCH_OPERATIONS, is_post_id,
};
use crate::x::urls;

/// 1 回の既定の件数
pub const DEFAULT_LIMIT: usize = 20;
/// 1 回の最大件数
pub const MAX_LIMIT: usize = 50;
/// 一覧（検索・プロフィール・フォロー中）の全体の時間
const TIMELINE_BUDGET: Duration = Duration::from_secs(45);
/// スクロールの間隔（応答を待つ時間）
const SCROLL_INTERVAL: Duration = Duration::from_millis(1500);
/// スクロールの最大回数
const MAX_SCROLLS: usize = 8;
/// ページを開いてから最初の応答を待つ時間
const FIRST_RESPONSE_WAIT: Duration = Duration::from_secs(15);
/// 「フォロー中」へ切り替えた要求が出るのを待つ時間
const TAB_SWITCH_WAIT: Duration = Duration::from_secs(10);
/// 「フォロー中」のタブに並べ替えのメニューの印（`aria-expanded`）が遅れて付くのを待つ時間
const SORT_MARK_WAIT: Duration = Duration::from_millis(1500);
/// 「フォロー中」の並べ替えのメニューが開いて落ち着くのを待つ時間
const SORT_MENU_WAIT: Duration = Duration::from_secs(5);
/// 並べ替えのメニューを読み直す間隔
const SORT_MENU_INTERVAL: Duration = Duration::from_millis(200);
/// 前のページの溜まったイベントを空にする上限
const DRAIN_BUDGET: Duration = Duration::from_secs(5);
/// `get_tweets` 全体の時間
const DETAILS_BUDGET: Duration = Duration::from_secs(90);
/// `get_tweets` で 1 件の最初の応答を待つ時間
const DETAIL_FIRST_WAIT: Duration = Duration::from_secs(12);
/// `get_tweets` で目的の投稿が無かったときに、別の操作の応答を待つ時間
const DETAIL_SECOND_WAIT: Duration = Duration::from_secs(3);
/// `get_tweets` の期限で打ち切る前に、届いて溜まっているイベントを処理する時間
const DETAIL_LATE_DRAIN: Duration = Duration::from_millis(500);
/// DOM 方式で詳細の投稿が描画されるのを読み直す間隔
const DOM_REREAD_INTERVAL: Duration = Duration::from_millis(250);
/// DOM 方式で、表示の切り替えが画面へ出るのを待つ時間
const DOM_SWITCH_WAIT: Duration = Duration::from_secs(5);
/// 表示を切り替えても画面が変わらなかったときの説明
const SCREEN_UNCHANGED: &str = "The screen did not change after switching the timeline.";

/// `get_tweets` 全体の時間。試験用ビルドだけが環境変数 `PLUMIVOX_DETAILS_BUDGET_MS` で短くできる
fn details_budget() -> Duration {
    #[cfg(feature = "test-fixture")]
    if let Some(budget) = crate::test_support::env_ms("PLUMIVOX_DETAILS_BUDGET_MS") {
        return DETAILS_BUDGET.min(budget);
    }
    DETAILS_BUDGET
}

/// 応答を待つ時間。試験用ビルドだけが環境変数 `PLUMIVOX_READ_WAIT_MS` で上限を短くできる
/// （応答なし・切り替え失敗の場面を待たせないため。製品のビルドでは既定のまま）
fn wait_limit(default: Duration) -> Duration {
    #[cfg(feature = "test-fixture")]
    if let Some(wait) = crate::test_support::env_ms("PLUMIVOX_READ_WAIT_MS") {
        return default.min(wait);
    }
    default
}

const TOOL_SEARCH: &str = "search_tweets";
const TOOL_PROFILE: &str = "get_my_posts";
const TOOL_FOLLOWING: &str = "get_following_feed";

/// 画面の最下部へスクロールして、そのときの高さを返す（定数）
const SCROLL_TO_BOTTOM: &str = "(function () { window.scrollTo(0, document.documentElement.scrollHeight); return document.documentElement.scrollHeight; })()";
/// 画面を送っていないか（真偽だけを返す定数）
const AT_TOP: &str = "window.scrollY <= 0";
/// HTML の読み込みが終わるのを待つ間に、届いた応答を見る間隔
const DOCUMENT_STEP_WAIT: Duration = Duration::from_millis(300);
/// 今の画面の高さ（定数）
const PAGE_HEIGHT: &str = "document.documentElement.scrollHeight";
/// 「Rate limit exceeded」の画面か（真偽だけを返す定数。本文は持ち出さない）。投稿・自己紹介・トレンドの文にこの句が
/// あるだけでは制限とみなさない。投稿の無い画面で、アプリの枠が無ければ本文全体が、枠があればナビ・右側の欄・利用者の欄・
/// リンク・編集欄の外の要素が、この句で始まる短い案内のときだけ制限とする
pub(crate) const RATE_LIMIT_PROBE: &str = r#"(function () {
  var body = document.body;
  if (!body || document.querySelector("article")) return false;
  function notice(element) {
    var text = String(element.innerText || "").replace(/\s+/g, " ").trim();
    return text.length <= 200 && /^rate limit exceeded\b/i.test(text);
  }
  if (!document.querySelector('main, [role="main"], [data-testid="primaryColumn"]')) return notice(body);
  var skip = 'nav, [role="navigation"], [role="banner"], aside, [role="complementary"], [data-testid="sidebarColumn"], ' +
    '[data-testid="UserCell"], [data-testid="UserName"], [data-testid="UserDescription"], [data-testid="trend"], ' +
    'a, [role="link"], input, textarea, [contenteditable], [role="textbox"], script, style, noscript';
  var all = body.querySelectorAll("*");
  for (var i = 0; i < all.length; i++) {
    var element = all[i];
    if (element.closest(skip) || element.querySelector(skip) || !element.getClientRects().length) continue;
    if (notice(element)) return true;
  }
  return false;
})()"#;

/// 本人確認の口（S4 の `account_check` を包む）。失敗は `SESSION_REQUIRED`・`ACCOUNT_MISMATCH` など
pub type AccountVerifier<'a> = &'a dyn Fn(&CdpPage, &CancelSignal) -> Result<()>;

/// 読み取りの呼び出しに共通する文脈
pub struct ReadContext<'a> {
    pub host: &'a BrowserHost,
    pub cancel: &'a CancelSignal,
    /// アカウントの設定名（出力の `account`・cursor の束縛に使う）
    pub account: &'a str,
    /// X のユーザー名（プロファイルの選択・プロフィール URL に使う）
    pub user_name: &'a str,
    /// ページを開く前の本人確認。`None` なら確認しない（S4 の接続前の暫定）
    pub verify_account: Option<AccountVerifier<'a>>,
    /// 想定外の画面で止まったときに残したタブ（呼び出し側が `browserSession` にする）
    pub kept: &'a std::sync::Mutex<Option<KeptTab>>,
}

// ---------------------------------------------------------------- 入力 ----

/// `search_tweets` の入力
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SearchRequest {
    pub keyword: String,
    pub following: bool,
    /// 開始（エポック秒, ISO 8601）
    pub start: Option<(i64, String)>,
    /// 終了（エポック秒, ISO 8601）
    pub end: Option<(i64, String)>,
    pub limit: usize,
    pub cursor: Option<String>,
}

/// `get_my_posts` の入力
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ProfileRequest {
    pub include_replies: bool,
    pub limit: usize,
    pub cursor: Option<String>,
}

/// `get_following_feed` の入力
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct FollowingRequest {
    pub limit: usize,
    pub cursor: Option<String>,
}

/// `get_tweets` の入力
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct TweetsRequest {
    /// 重複を除いた投稿 ID（指定順）
    pub ids: Vec<String>,
}

fn bad(code: &str, message: &str) -> AppError {
    AppError::new(code, message)
}

fn utf16_len(s: &str) -> usize {
    s.encode_utf16().count()
}

fn read_limit(input: &Value) -> Result<usize> {
    match input.get("limit") {
        None | Some(Value::Null) => Ok(DEFAULT_LIMIT),
        Some(v) => v
            .as_u64()
            .filter(|n| (1..=MAX_LIMIT as u64).contains(n))
            .map(|n| n as usize)
            .ok_or_else(|| bad("INVALID_INPUT", "limit must be an integer from 1 to 50.")),
    }
}

fn read_cursor(input: &Value) -> Result<Option<String>> {
    match input.get("cursor") {
        None | Some(Value::Null) => Ok(None),
        Some(Value::String(s)) if !s.is_empty() => Ok(Some(s.clone())),
        Some(_) => Err(bad(
            "INVALID_CURSOR",
            "The cursor must be a non-empty string.",
        )),
    }
}

/// 検索語の検証（語句は引用符で囲んで渡すので、引用符・バックスラッシュ・制御文字は拒否する）
fn validate_keyword(keyword: &str) -> Result<String> {
    let keyword = keyword.trim();
    let invalid = keyword.is_empty()
        || utf16_len(keyword) > 512
        || keyword
            .chars()
            .any(|c| c == '"' || c == '\\' || c.is_control() || c == '\u{2028}' || c == '\u{2029}');
    if invalid {
        return Err(bad(
            "INVALID_SEARCH",
            "The keyword must be a non-empty phrase of at most 512 characters. Quotes, backslashes and control characters are not allowed.",
        ));
    }
    Ok(keyword.to_string())
}

/// 検索の日時（ISO 8601・秒まで・タイムゾーン付き）を `(エポック秒, UTC の ISO 8601)` にする
fn search_time(v: Option<&Value>) -> Result<Option<(i64, String)>> {
    static FORMAT: OnceLock<Regex> = OnceLock::new();
    let Some(v) = v.filter(|v| !v.is_null()) else {
        return Ok(None);
    };
    let s = v.as_str().unwrap_or("");
    let format = FORMAT.get_or_init(|| {
        Regex::new(r"^\d{4}-\d{2}-\d{2}T\d{2}:\d{2}:\d{2}(Z|[+-]\d{2}:\d{2})$").unwrap()
    });
    if !format.is_match(s) {
        return Err(bad(
            "INVALID_SEARCH",
            "Specify date-times in ISO 8601 with seconds precision and a time zone.",
        ));
    }
    let missing = || {
        bad(
            "INVALID_SEARCH",
            "The search date-time is invalid. Specify a date and time that exist.",
        )
    };
    let t = DateTime::parse_from_rfc3339(s).map_err(|_| missing())?;
    if s.get(17..19) == Some("60") {
        return Err(missing());
    }
    Ok(Some((
        t.timestamp(),
        t.to_utc().to_rfc3339_opts(SecondsFormat::Secs, true),
    )))
}

impl SearchRequest {
    /// MCP の入力（`keyword`・`scope`・`startTime`・`endTime`・`limit`・`cursor`）を検証する
    pub fn from_input(input: &Value) -> Result<Self> {
        let keyword = validate_keyword(input["keyword"].as_str().unwrap_or(""))?;
        let following = match input.get("scope").and_then(Value::as_str).unwrap_or("all") {
            "all" => false,
            "following" => true,
            _ => return Err(bad("INVALID_SEARCH", "Set scope to all or following.")),
        };
        let start = search_time(input.get("startTime"))?;
        let end = search_time(input.get("endTime"))?;
        if let (Some(s), Some(e)) = (&start, &end)
            && s.0 >= e.0
        {
            return Err(bad(
                "INVALID_SEARCH",
                "The start time must be earlier than the end time.",
            ));
        }
        Ok(SearchRequest {
            keyword,
            following,
            start,
            end,
            limit: read_limit(input)?,
            cursor: read_cursor(input)?,
        })
    }

    fn scope(&self) -> &'static str {
        if self.following { "following" } else { "all" }
    }

    fn conditions(&self) -> String {
        let epoch =
            |t: &Option<(i64, String)>| t.as_ref().map(|t| t.0.to_string()).unwrap_or_default();
        cursor::condition_hash(
            TOOL_SEARCH,
            &[
                &self.keyword,
                self.scope(),
                &epoch(&self.start),
                &epoch(&self.end),
            ],
        )
    }
}

impl ProfileRequest {
    /// MCP の入力（`includeReplies`・`limit`・`cursor`）を検証する
    pub fn from_input(input: &Value) -> Result<Self> {
        let include_replies = match input.get("includeReplies") {
            None | Some(Value::Null) => false,
            Some(Value::Bool(b)) => *b,
            Some(_) => return Err(bad("INVALID_INPUT", "includeReplies must be a boolean.")),
        };
        Ok(ProfileRequest {
            include_replies,
            limit: read_limit(input)?,
            cursor: read_cursor(input)?,
        })
    }
}

impl FollowingRequest {
    /// MCP の入力（`limit`・`cursor`）を検証する
    pub fn from_input(input: &Value) -> Result<Self> {
        Ok(FollowingRequest {
            limit: read_limit(input)?,
            cursor: read_cursor(input)?,
        })
    }
}

impl TweetsRequest {
    /// MCP の入力（`tweetIds`: 1〜20 件の数字の文字列）を検証する
    pub fn from_input(input: &Value) -> Result<Self> {
        let items = input["tweetIds"]
            .as_array()
            .filter(|a| (1..=20).contains(&a.len()))
            .ok_or_else(|| bad("INVALID_INPUT", "Specify 1 to 20 post IDs."))?;
        let mut seen = HashSet::new();
        let mut ids = Vec::new();
        for item in items {
            let id = item
                .as_str()
                .filter(|s| is_post_id(s))
                .ok_or_else(|| bad("INVALID_INPUT", "Post IDs must be numeric strings."))?;
            if seen.insert(id) {
                ids.push(id.to_string());
            }
        }
        Ok(TweetsRequest { ids })
    }
}

// ------------------------------------------------------------------ URL ----

/// 検索の URL（組み立ては `x::urls`）
fn search_target(req: &SearchRequest, since: Option<i64>, until: Option<i64>) -> String {
    urls::search_url(
        &urls::search_query(&req.keyword, since, until),
        req.following,
    )
}

/// プロフィールの URL。設定のユーザー名の形が不正なら失敗
fn profile_target(user_name: &str, include_replies: bool) -> Result<String> {
    urls::profile_url(user_name, include_replies)
        .ok_or_else(|| bad("INVALID_INPUT", "The configured X user name is invalid."))
}

/// 個別の投稿の URL。ID の形は入力の検証で済んでいるが、念のため失敗を返す
fn status_target(id: &str) -> Result<String> {
    urls::status_url(id).ok_or_else(|| bad("INVALID_INPUT", "Post IDs must be numeric strings."))
}

// ------------------------------------------------------ 失敗の種類・解釈 ----

enum Fail {
    Browser(BrowserError),
    App(AppError),
}

impl From<BrowserError> for Fail {
    fn from(e: BrowserError) -> Self {
        Fail::Browser(e)
    }
}

impl From<AppError> for Fail {
    fn from(e: AppError) -> Self {
        Fail::App(e)
    }
}

impl From<SelectError> for Fail {
    fn from(e: SelectError) -> Self {
        Fail::App(e.into())
    }
}

fn unexpected_screen(message: &str) -> AppError {
    AppError::new("BROWSER_UNEXPECTED_SCREEN", message)
}

fn rate_limited() -> AppError {
    AppError::new(
        "RATE_LIMITED",
        "X rate-limited this read. It was not retried automatically. Wait before reading again.",
    )
}

/// 応答の本文が X のレート制限（コード 88・「Rate limit exceeded」）を示しているか
fn body_is_rate_limited(body: &Value) -> bool {
    body["errors"].as_array().is_some_and(|errors| {
        errors.iter().any(|e| {
            e["code"] == 88
                || e["message"]
                    .as_str()
                    .is_some_and(|m| m.to_ascii_lowercase().contains("rate limit exceeded"))
        })
    })
}

/// 観測 1 件の解釈
enum Parsed {
    Body(timeline::Extracted),
    /// 本文が取れなかった（DOM 方式で補う）
    NoBody,
    /// X のエラーだけの本文（タイムラインを含まない）
    ErrorsOnly,
}

fn interpret(obs: &Observation) -> Result<Parsed> {
    if obs.status == Some(429) {
        return Err(rate_limited());
    }
    let ok = !obs.failed && obs.status.is_some_and(|s| (200..300).contains(&s));
    if !ok {
        return Err(unexpected_screen("The timeline request did not succeed."));
    }
    let Some(body) = &obs.body else {
        return Ok(Parsed::NoBody);
    };
    if body_is_rate_limited(body) {
        return Err(rate_limited());
    }
    let extracted = timeline::extract(body);
    match extracted.shape {
        timeline::Shape::Timeline => Ok(Parsed::Body(extracted)),
        // X のエラー本文。文面・コードは応答にも診断にも出さない。扱いは呼び出し側が決める
        // （一覧は失敗、詳細は「その ID は見つからない」）
        timeline::Shape::ErrorsOnly => Ok(Parsed::ErrorsOnly),
        // 形が認識できない本文は、0 件の末尾とは扱わず DOM の方式で補う
        timeline::Shape::Unrecognized => Ok(Parsed::NoBody),
    }
}

// ------------------------------------------------------------ 読み取りの結果 ----

/// 一覧 1 回分の結果
struct Outcome {
    posts: Vec<Post>,
    skipped_promoted: usize,
    scrolls: usize,
    reached_end: bool,
    overflow: bool,
    dom: bool,
    /// 続きで、返せる投稿が無いまま末尾にも届かなかった
    boundary_missed: bool,
    /// 次の cursor の中身
    next: Option<Boundary>,
}

impl Outcome {
    fn stopped_by(&self, limit: usize) -> &'static str {
        if self.reached_end && !self.overflow {
            "end"
        } else if self.posts.len() >= limit {
            "limit"
        } else {
            "timeout"
        }
    }
}

/// 一覧の応答 JSON。`has_next` は「まだ先がありうる」こと
fn page_json(ctx: &ReadContext, out: &Outcome, limit: usize, binding: &Binding) -> Value {
    let stopped_by = out.stopped_by(limit);
    let has_next = out.boundary_missed || (stopped_by != "end" && !out.posts.is_empty());
    let boundary = out.next.as_ref().filter(|_| has_next);
    let next = boundary.and_then(|b| cursor::encode(binding, b));
    let mut coverage = json!({
        "source": if out.dom { "dom" } else { "network" },
        "scrolls": out.scrolls,
        "reachedEnd": stopped_by == "end",
        "stoppedBy": stopped_by,
        "skippedPromoted": out.skipped_promoted,
        "tweetContinuationAvailable": next.is_some(),
    });
    if out.boundary_missed {
        coverage["tweetContinuationUnavailableReason"] = json!("scroll_limit");
    } else if has_next && next.is_none() {
        coverage["tweetContinuationUnavailableReason"] = json!("cursor_unavailable");
    }
    json!({
        "account": ctx.account,
        "tweets": out.posts.iter().map(Post::to_json).collect::<Vec<_>>(),
        "hasNextPage": has_next,
        "nextCursor": next,
        "coverage": coverage,
    })
}

// ------------------------------------------------------- ページの操作 ----

/// `with_page` の中の処理を `Fail` で書けるようにする。アプリの失敗はタブを閉じてから返す
fn run<T>(
    ctx: &ReadContext,
    f: impl FnOnce(&CdpPage) -> std::result::Result<T, Fail>,
) -> Result<T> {
    let launched = ctx
        .host
        .with_page_kept(ctx.user_name, Purpose::Read, ctx.cancel, |page| {
            match f(page) {
                Ok(v) => Ok((Ok(v), None)),
                Err(Fail::Browser(e)) => Err(e),
                // 人間チェックの画面へ移されていたのなら、タブは残さず、本人が解く案内を返す
                Err(Fail::App(e))
                    if e.code == "BROWSER_UNEXPECTED_SCREEN"
                        && let Some(check) = shown_human_check(page, ctx.cancel) =>
                {
                    Ok((Err(check), None))
                }
                // 想定外の画面で止まったら、タブを残して AI が `browser_snapshot` で見られるようにする
                Err(Fail::App(e)) if e.code == "BROWSER_UNEXPECTED_SCREEN" => {
                    let kept = interactive::keep_tab(page, &[], ctx.cancel);
                    let ttl = kept.as_ref().map(|_| interactive::idle_ttl());
                    if let Ok(mut slot) = ctx.kept.lock() {
                        *slot = kept;
                    }
                    Ok((Err(e), ttl))
                }
                Err(Fail::App(e)) => Ok((Err(e), None)),
            }
        });
    // 残すタブを記録できずに閉じた（`with_page_kept` が失敗を返した）ときは、実在しないタブの
    // セッションを登録しないよう、残す指定を空に戻す
    if launched.is_err()
        && let Ok(mut slot) = ctx.kept.lock()
    {
        *slot = None;
    }
    launched?
}

/// 今の画面が人間チェックなら、その失敗を返す（画面を読めなければ、違うものとして扱う）
fn shown_human_check(page: &CdpPage, cancel: &CancelSignal) -> Option<AppError> {
    let view = script::collect(page, &ScriptOptions::default(), cancel).ok()?;
    reject_human_check(&view).err()
}

/// Page・Network を有効にして観測を始め、本人確認をする
fn prepare(
    page: &CdpPage,
    ctx: &ReadContext,
    operations: &[&str],
) -> std::result::Result<NetworkObserver, Fail> {
    page.enable(ctx.cancel)?;
    let observer = NetworkObserver::start(page, operations, ctx.cancel)?;
    if let Some(verify) = ctx.verify_account {
        verify(page, ctx.cancel)?;
    }
    Ok(observer)
}

/// 溜まっているイベントを全部処理して観測を捨てる（前のページの要求を今回のものと混ぜない）。空にできなければ失敗
fn drain(
    observer: &mut NetworkObserver,
    page: &CdpPage,
    cancel: &CancelSignal,
) -> std::result::Result<(), BrowserError> {
    if observer.pump(page, Duration::from_millis(100), cancel)?
        && !observer.pump_queued(page, DRAIN_BUDGET, cancel)?.complete
    {
        return Err(BrowserError::Timeout(
            "the page kept sending network events".into(),
        ));
    }
    observer.take_done();
    Ok(())
}

/// 今回のページで出た要求の観測を、時間内に 1 件待つ（古いものは読み飛ばす）
fn wait_observation(
    observer: &mut NetworkObserver,
    page: &CdpPage,
    operations: &[&str],
    started: Instant,
    timeout: Duration,
    cancel: &CancelSignal,
) -> std::result::Result<Option<Observation>, BrowserError> {
    let deadline = Instant::now() + timeout;
    loop {
        let left = deadline.saturating_duration_since(Instant::now());
        match observer.wait_for(page, operations, started, left, cancel)? {
            Some(o) if o.requested_at >= started => return Ok(Some(o)),
            Some(_) => {}
            None => return Ok(None),
        }
    }
}

/// 応答が来なかったときの失敗（レート制限の画面か、人間チェックの画面か、想定外の画面か）
fn no_response(page: &CdpPage, message: &str, cancel: &CancelSignal) -> Fail {
    match page.evaluate(RATE_LIMIT_PROBE, cancel) {
        Ok(Value::Bool(true)) => return Fail::App(rate_limited()),
        Err(e) => return Fail::Browser(e),
        Ok(_) => {}
    }
    match script::collect(page, &ScriptOptions::default(), cancel) {
        Ok(view) => match reject_human_check(&view) {
            Err(e) => Fail::App(e),
            Ok(()) => Fail::App(unexpected_screen(message)),
        },
        Err(e) => Fail::Browser(e),
    }
}

/// 最初の応答を待つ。来なくても、ページの HTML を読めなかったのなら、本文の無い観測を返して DOM 方式へ進ませる
fn first_observation(
    observer: &mut NetworkObserver,
    page: &CdpPage,
    operations: &[&str],
    started: Instant,
    timeout: Duration,
    cancel: &CancelSignal,
) -> std::result::Result<Observation, Fail> {
    match wait_observation(observer, page, operations, started, timeout, cancel)? {
        Some(found) => Ok(found),
        None => missing_observation(observer, page, started, cancel),
    }
}

/// 最初の応答が時間内に来なかったときの扱い
fn missing_observation(
    observer: &mut NetworkObserver,
    page: &CdpPage,
    started: Instant,
    cancel: &CancelSignal,
) -> std::result::Result<Observation, Fail> {
    match (
        no_response(
            page,
            "The expected timeline response did not arrive.",
            cancel,
        ),
        observer.take_unread_page(started),
    ) {
        (Fail::App(e), Some(unread)) if e.code == "BROWSER_UNEXPECTED_SCREEN" => Ok(unread),
        (fail, _) => Err(fail),
    }
}

/// 一覧を読む間に使うページと観測
struct Source<'a> {
    page: &'a CdpPage,
    observer: &'a mut NetworkObserver,
    operations: &'a [&'a str],
    /// この時刻より後に出た要求だけを読む
    since: Instant,
    /// 全体の期限
    deadline: Instant,
    cancel: &'a CancelSignal,
}

impl Source<'_> {
    fn wait(
        &mut self,
        timeout: Duration,
    ) -> std::result::Result<Option<Observation>, BrowserError> {
        wait_observation(
            self.observer,
            self.page,
            self.operations,
            self.since,
            timeout,
            self.cancel,
        )
    }
}

/// 直近に取り込んだ応答の種類
#[derive(Clone, Copy)]
enum Tail {
    /// 投稿か広告があり、Bottom cursor もある（続きがありうる）
    More,
    /// 投稿も広告も無い
    Empty,
    /// ほか
    Other,
}

struct Run {
    /// 読んでいる並び。`dom` なら画面だけ、そうでなければ応答だけ
    tape: Tape,
    /// 返す件数の上限
    limit: usize,
    /// 受け取った cursor
    cursor: Option<Boundary>,
    /// 確かな投稿だけで上限に達したので、これ以上読まない
    full: bool,
    skipped_promoted: usize,
    reached_end: bool,
    /// 応答から返せる投稿が無いので、最初に見えている画面の分を返す（以後の応答の投稿は使わない）
    dom: bool,
    scrolls: usize,
    /// 直前に見た Bottom cursor
    last_cursor: Option<String>,
    /// 表示を切り替える前の画面の一覧（切り替えていない・切り替わりを確かめた後は空）
    before: Vec<String>,
    /// 届いたが、まだ取り込んでいない応答
    pending: VecDeque<Observation>,
    /// 応答の本文を読めなかったので、これ以上読まない（末尾とは言わない）
    cut: bool,
    /// 画面で見た広告
    ads: SeenAds,
    tail: Tail,
    /// 応答で投稿か広告を読んだ
    seen_items: bool,
}

impl Run {
    fn new(limit: usize, cursor: Option<Boundary>) -> Self {
        Run {
            tape: Tape::default(),
            limit,
            cursor,
            full: false,
            skipped_promoted: 0,
            reached_end: false,
            dom: false,
            scrolls: 0,
            last_cursor: None,
            before: Vec::new(),
            pending: VecDeque::new(),
            cut: false,
            ads: SeenAds::default(),
            tail: Tail::Other,
            seen_items: false,
        }
    }

    /// 今の並びから、返す投稿を決める
    fn plan(&self, finished: bool, stop: bool) -> Plan {
        listing::plan(
            self.tape.view(),
            self.cursor.as_ref(),
            self.limit,
            finished,
            stop,
        )
    }

    /// 応答の本文を読めないので、読めた応答の分だけを返して止める。返せる投稿が無いときだけ、画面を使う。応答の投稿と
    /// 画面の投稿は、つなぐ位置を確かめられないので、1 つの並びに混ぜない
    fn lose_responses(&mut self) {
        if self.dom {
            return;
        }
        self.reached_end = false;
        if self.has_posts() {
            self.cut = true;
        } else {
            self.dom = true;
            self.tape = Tape::default();
            self.skipped_promoted = 0;
        }
    }

    /// 最初に見えている画面の投稿を取り込む。続きは見えていないので、ここで止める
    fn take_screen(&mut self, mut shown: Vec<Post>, promoted: usize) {
        self.skipped_promoted += promoted;
        // 固定の見出しの付いた先頭の投稿は、リポストではない（並び順の分かる、本人の投稿）
        if let Some(post) = shown.first_mut().filter(|p| p.pinned) {
            post.order = Order::Own;
        }
        self.tape.add(shown.into_iter().map(Item::screen).collect());
        self.cut = true;
    }

    /// 応答の投稿と広告の数を取り込む
    fn take_page(&mut self, posts: Vec<Post>, promoted: usize) {
        self.skipped_promoted += promoted;
        self.tape
            .add(posts.into_iter().map(Item::response).collect());
        self.full = self.plan(false, false).full;
    }

    /// 最初に見えている画面を読む。描画の途中かもしれないので、続けて 2 回同じになるまで待つ。画面を送った後なら、一覧の
    /// 始めが見えていないので使わない。続きを読む回も、画面と返した投稿とのつながりを確かめられないので使わない。
    /// 切り替えの応答は描画より先に届きうるので、画面の一覧が切り替え前のもののままの間は待つ。変わらなければ、
    /// 切り替え前の投稿を返さずに止める
    fn read_screen(&mut self, source: &mut Source) -> std::result::Result<(), Fail> {
        if self.cursor.is_some() {
            self.cut = true;
            return Ok(());
        }
        let (page, cancel) = (source.page, source.cancel);
        let until = Instant::now() + wait_limit(DOM_SWITCH_WAIT);
        while !self.before.is_empty()
            && dom_timeline::signature(page, cancel)?.starts_with(&self.before)
        {
            if Instant::now() >= until {
                return Err(unexpected_screen(SCREEN_UNCHANGED).into());
            }
            cancel.sleep(DOM_REREAD_INTERVAL)?;
        }
        self.before.clear();
        let until = source
            .deadline
            .min(Instant::now() + wait_limit(FIRST_RESPONSE_WAIT));
        let mut last = (Vec::new(), 0);
        while page.evaluate(AT_TOP, cancel)? == true {
            let shown = dom_timeline::collect_from_top(page, &mut self.ads, cancel)?;
            if !shown.0.is_empty() && shown == last {
                self.take_screen(shown.0, shown.1);
                return Ok(());
            }
            if Instant::now() >= until {
                // 投稿は確かめられなかったが、広告は数えたことを伝える
                self.skipped_promoted += shown.1;
                break;
            }
            last = shown;
            cancel.sleep(DOM_REREAD_INTERVAL)?;
        }
        self.cut = true;
        Ok(())
    }

    /// 応答を取り込む
    fn receive(&mut self, obs: Observation, source: &mut Source) -> std::result::Result<(), Fail> {
        self.pending.push_back(obs);
        self.catch_up(source)
    }

    /// 届いている応答を順に取り込む。本文を読めない応答があって返せる投稿が無ければ、残りの応答の失敗を確かめてから
    /// 画面を読む
    fn catch_up(&mut self, source: &mut Source) -> std::result::Result<(), Fail> {
        while !self.cut && !self.full {
            if let Some(obs) = self.pending.pop_front() {
                self.handle(&obs)?;
            } else if self.dom {
                self.read_screen(source)?;
            } else {
                break;
            }
        }
        Ok(())
    }

    fn handle(&mut self, obs: &Observation) -> Result<()> {
        match interpret(obs)? {
            // 画面から読む間は、応答の投稿を使わない（失敗の応答だけは上と下で止める）
            Parsed::Body(_) if self.dom => {}
            Parsed::Body(e) => {
                // 末尾: 正しい形で投稿も広告も 0 件、かつ Bottom cursor が無いか前回と同じ
                let empty = e.posts.is_empty() && e.skipped_promoted == 0;
                if empty && (e.bottom_cursor.is_none() || e.bottom_cursor == self.last_cursor) {
                    self.reached_end = true;
                }
                self.seen_items |= !empty;
                self.tail = match (empty, &e.bottom_cursor) {
                    (true, _) => Tail::Empty,
                    (false, Some(_)) => Tail::More,
                    (false, None) => Tail::Other,
                };
                if e.bottom_cursor.is_some() {
                    self.last_cursor.clone_from(&e.bottom_cursor);
                }
                self.take_page(e.posts, e.skipped_promoted);
            }
            Parsed::NoBody => self.lose_responses(),
            Parsed::ErrorsOnly => {
                return Err(unexpected_screen(
                    "The timeline response did not contain a timeline.",
                ));
            }
        }
        Ok(())
    }

    /// 返せる投稿があるか
    fn has_posts(&self) -> bool {
        !self.plan(false, true).posts.is_empty()
    }

    fn finish(self) -> Outcome {
        let plan = self.plan(self.reached_end, true);
        let posts: Vec<Post> = plan
            .posts
            .iter()
            .map(|&i| (*self.tape.view()[i].post).clone())
            .collect();
        Outcome {
            boundary_missed: self.cursor.is_some() && posts.is_empty() && !self.reached_end,
            posts,
            overflow: plan.overflow,
            next: plan.next,
            skipped_promoted: self.skipped_promoted,
            scrolls: self.scrolls,
            reached_end: self.reached_end,
            dom: self.dom,
        }
    }
}

/// スクロールの 1 周: 最下部へ送り、間隔の間に届く応答を取り込む。応答が来たか、画面の高さが変わったかを返す
fn scroll_once(run: &mut Run, source: &mut Source) -> std::result::Result<bool, Fail> {
    let (page, cancel) = (source.page, source.cancel);
    let before = page.evaluate(SCROLL_TO_BOTTOM, cancel)?;
    run.scrolls += 1;
    let until = Instant::now() + wait_limit(SCROLL_INTERVAL);
    let mut responded = false;
    while !run.cut && !run.full {
        let left = until.saturating_duration_since(Instant::now());
        if left.is_zero() {
            break;
        }
        match source.wait(left)? {
            Some(obs) => {
                responded = true;
                run.receive(obs, source)?;
            }
            None => break,
        }
    }
    let after = page.evaluate(PAGE_HEIGHT, cancel)?;
    Ok(responded || after != before)
}

/// 画面の一覧 `listed`（描画されている投稿の ID）が、応答 `e` の最初のページを出したものか。違う投稿が 2 件以上あって、すべて応答に
/// あれば最初のページ。同じ投稿は別の位置にも出る（リポスト・固定投稿・会話の親）ので、応答に無いものが 1 件でもあれば
/// 続きのページとし、1 件だけの一致では決めずに `None` を返す（投稿が無いときも）。応答の中の位置は見ない（固定投稿は、
/// 応答では一覧の後ろに置かれることがある）。次のページまで描画されていれば続きと誤るが、画面から読むだけで、投稿は黙って
/// 抜けない
fn shows_first_page(listed: &[String], e: &timeline::Extracted) -> Option<bool> {
    // 広告は応答の投稿に入れていないので、画面からも除いて比べる
    let shown: Vec<_> = listed
        .iter()
        .filter(|id| !e.promoted_ids.contains(*id))
        .collect();
    // 画面のリポストは、元の投稿の ID を持つ
    let read = |id: &&String| {
        let is = |p: &Post| p.id == **id || p.original.as_ref() == Some(*id);
        e.posts.iter().any(is)
    };
    if !shown.iter().all(read) {
        return Some(false);
    }
    // 固定投稿とそのリポストのように、同じ投稿が並ぶことがあるので、違う投稿の数で数える
    shown.iter().any(|id| *id != shown[0]).then_some(true)
}

/// 最初に届いた応答 `first` が続きのページのもので、最初のページを読めていないか。要求の URL から分からなければ、
/// 描画されている一覧（窓の外でもよい）の投稿と比べる（`shows_first_page`）。`before`（切り替える直前の画面の
/// 一覧）があれば、画面が変わってから比べる。画面の投稿が 1 件のままなら、その 1 件で決める。投稿の応答なのに描画されない
/// まま期限になったら、最初のページとは言えないので、読めていないとみなす
fn starts_after_the_first_page(
    first: &Observation,
    before: &[String],
    source: &mut Source,
    ads: &mut SeenAds,
) -> std::result::Result<bool, Fail> {
    let Parsed::Body(e) = interpret(first)? else {
        return Ok(false);
    };
    if let Some(continuation) = first.continuation {
        return Ok(continuation);
    }
    // 描画を待つのは全体の期限まで。投稿の無い応答と切り替えの後は、画面が変わらないこともあるので短くする
    let mut left = source.deadline.saturating_duration_since(Instant::now());
    if e.posts.is_empty() || !before.is_empty() {
        left = left.min(DOM_SWITCH_WAIT);
    }
    let until = Instant::now() + wait_limit(left);
    let mut others = 0;
    let mut alone_since = None;
    let mut last = Vec::new();
    loop {
        let expired = Instant::now() >= until;
        let drawn = before.is_empty()
            || !dom_timeline::signature(source.page, source.cancel)?.starts_with(before);
        let listed = dom_timeline::listed_ids(source.page, ads, source.cancel)?;
        if !drawn {
            // 切り替える前の画面の広告は、切り替えた後の画面では普通の投稿かもしれない
            *ads = SeenAds::default();
        }
        let shown = shows_first_page(&listed, &e);
        let alone = shown.is_none() && listed.iter().any(|id| !e.promoted_ids.contains(id));
        // 描画の途中かもしれないので、続けて 2 回同じになってから決める
        if shown == Some(true) && (drawn && listed == last || expired) {
            return Ok(false);
        }
        // 2 件目が描画されなければ、1 件の一致で決める
        if alone && drawn {
            let since = *alone_since.get_or_insert_with(Instant::now);
            if since.elapsed() >= wait_limit(DOM_SWITCH_WAIT) {
                return Ok(false);
            }
        }
        if alone && expired {
            return Ok(false);
        }
        others = if drawn && shown == Some(false) {
            others + 1
        } else {
            0
        };
        if others == 2 {
            return Ok(true);
        }
        if expired {
            return Ok(shown.is_some() || !e.posts.is_empty());
        }
        last = listed;
        source.cancel.sleep(DOM_REREAD_INTERVAL)?;
    }
}

/// 最初に届いた応答が埋め込みの結果でなく、ページの HTML がまだ通信中なら、終わるまで待つ。埋め込みの最初のページが
/// 後から届いたら、先頭に置く
fn first_page_first(
    first: Observation,
    source: &mut Source,
) -> std::result::Result<VecDeque<Observation>, Fail> {
    let mut found = VecDeque::from([first]);
    let until = Instant::now() + wait_limit(FIRST_RESPONSE_WAIT);
    while found[0].continuation != Some(false)
        && source.observer.loading_document(source.since)
        && Instant::now() < until
    {
        // HTML が終わると、埋め込みの結果もすぐに取り出せる
        while let Some(obs) = source.wait(wait_limit(DOCUMENT_STEP_WAIT))? {
            if obs.continuation == Some(false) {
                found.push_front(obs);
                break;
            }
            found.push_back(obs);
        }
    }
    Ok(found)
}

/// 最初の応答の後、件数・時間・回数の上限か末尾までスクロールする。
/// `first` は、呼び出し側が既に受け取った最初の応答と、最後に表示を切り替えた時点（以降の観測を区切る）。
/// 無ければここで待ち、`started` で区切る。全体の時間はどちらも `started` から数える
fn collect_timeline(
    page: &CdpPage,
    ctx: &ReadContext,
    observer: &mut NetworkObserver,
    operations: &[&str],
    started: Instant,
    mut run: Run,
    first: Option<(Observation, Switched)>,
) -> std::result::Result<Outcome, Fail> {
    let cancel = ctx.cancel;
    let (
        first,
        Switched {
            since,
            before,
            skipped,
        },
    ) = match first {
        Some(first) => first,
        None => (
            first_observation(
                observer,
                page,
                operations,
                started,
                wait_limit(FIRST_RESPONSE_WAIT),
                cancel,
            )?,
            Switched {
                since: started,
                before: Vec::new(),
                skipped: false,
            },
        ),
    };
    let mut source = Source {
        page,
        observer,
        operations,
        since,
        deadline: started + TIMELINE_BUDGET,
        cancel,
    };
    run.before = before;
    // 表示を切り替えた後は、最初のページも通信で届くので、ページの HTML は待たない
    run.pending = if run.before.is_empty() {
        first_page_first(first, &mut source)?
    } else {
        VecDeque::from([first])
    };
    // 最初に届いたのが続きのページなら、最初のページは読めていないので、応答は使わない
    if starts_after_the_first_page(&run.pending[0], &run.before, &mut source, &mut run.ads)? {
        run.lose_responses();
    }
    run.catch_up(&mut source)?;
    // 最初のページと並んで出た続きのページが今の一覧のものなら、X はそれを取り直さず、間の投稿が黙って抜ける。
    // 最初のページで止める
    if skipped && !run.full && !run.reached_end {
        run.lose_responses();
        run.catch_up(&mut source)?;
    }
    let mut extra_wait_used = false;
    while !run.reached_end
        && !run.cut
        && !run.full
        && run.scrolls < MAX_SCROLLS
        && Instant::now() < source.deadline
    {
        cancel.check()?;
        if !scroll_once(&mut run, &mut source)? && !run.cut && !run.full {
            // 次のページの要求が通信中なら、全体の時間の中で待つ。来なければ末尾とは言わない
            if source.observer.awaiting(operations, since) {
                let left = wait_limit(source.deadline.saturating_duration_since(Instant::now()));
                match source.wait(left)? {
                    Some(obs) => {
                        run.receive(obs, &mut source)?;
                        continue;
                    }
                    None => break,
                }
            }
            // 0 件か境界の手前で、次のページの cursor がある間は、遅れて届くだけかもしれない。
            // 末尾と断定する前に 1 回だけ追加で待ち、それでも来なければ末尾とは言わない
            let now = run.plan(false, false);
            let pending = now.posts.is_empty() || !now.passed;
            let unconfirmed = pending && run.last_cursor.is_some();
            let cut_short = match run.tail {
                Tail::More => true,
                // 空のページは、それまでに読んだものがあれば末尾
                Tail::Empty => !run.seen_items,
                Tail::Other => unconfirmed,
            };
            if (cut_short || unconfirmed) && !extra_wait_used {
                extra_wait_used = true;
                continue;
            }
            run.reached_end = !cut_short;
            break;
        }
    }
    run.reached_end &= !run.cut;
    // 途中で人間チェックへ移されたのなら、末尾ではない（読めた分は返し、0 件なら本人が解く案内にする）
    if !run.full
        && let Some(check) = shown_human_check(page, cancel)
    {
        if !run.has_posts() {
            return Err(check.into());
        }
        run.reached_end = false;
    }
    Ok(run.finish())
}

/// URL を開いて一覧を集める
fn read_url(
    ctx: &ReadContext,
    operations: &'static [&'static str],
    url: &str,
    reading: Run,
) -> Result<Outcome> {
    run(ctx, |page| {
        let mut observer = prepare(page, ctx, operations)?;
        drain(&mut observer, page, ctx.cancel)?;
        observer.watch_documents();
        let started = Instant::now();
        observer.expect_loader(page.navigate(url, ctx.cancel)?);
        collect_timeline(page, ctx, &mut observer, operations, started, reading, None)
    })
}

/// ホームのタブ一覧の 2 番目（フォロー中）
fn following_tab(candidates: &[Candidate]) -> std::result::Result<&Candidate, Fail> {
    select::find(candidates, &Query::new().role("tab").in_dialog(false))
        .get(1)
        .copied()
        .ok_or_else(|| unexpected_screen("The home timeline tabs were not found.").into())
}

/// `since` より後に出た「フォロー中」の要求の応答を待つ。来なければ `message` で止める。続きのページの応答は飛ばして
/// 最初のページを待ち、時間内に続きしか来なければそれを返す（呼び出し側は画面から読む）。`bool` は、最初のページの
/// 応答が終わる前に、続きのページの要求が出ていたか
fn following_response(
    page: &CdpPage,
    observer: &mut NetworkObserver,
    since: Instant,
    message: &str,
    cancel: &CancelSignal,
) -> std::result::Result<(Observation, bool), Fail> {
    let deadline = Instant::now() + wait_limit(TAB_SWITCH_WAIT);
    let mut later = None;
    loop {
        let left = deadline.saturating_duration_since(Instant::now());
        match wait_observation(observer, page, FOLLOWING_OPERATIONS, since, left, cancel)? {
            Some(obs) if obs.continuation == Some(true) => {
                // 飛ばす応答でも、レート制限と失敗は見逃さない
                interpret(&obs)?;
                later = Some(obs);
            }
            Some(obs) => {
                let overlapped = obs.overlapped.is_some_and(|at| at >= since);
                return Ok((obs, later.is_some() || overlapped));
            }
            None => {
                return later
                    .map(|obs| (obs, true))
                    .ok_or_else(|| no_response(page, message, cancel));
            }
        }
    }
}

/// 開いた並べ替えのメニューの 1 番目（最新）を返す。項目は 2 つ（最新・人気）で、どちらか 1 つだけが選ばれている。
/// 表示名は言語で変わるので見ない。開く途中で動いている間は待つ
fn latest_option(page: &CdpPage, cancel: &CancelSignal) -> std::result::Result<Candidate, Fail> {
    let deadline = Instant::now() + wait_limit(SORT_MENU_WAIT);
    let query = Query::new().role("menuitemradio").in_article(false);
    let mut before = None;
    loop {
        let view = script::collect(page, &ScriptOptions::default(), cancel)?;
        reject_human_check(&view)?;
        if let [latest, popular] = select::find(&view.candidates, &query)[..]
            && matches!(
                (latest.checked, popular.checked),
                (Some(true), Some(false)) | (Some(false), Some(true))
            )
        {
            if before == Some(latest.center) {
                return Ok(latest.clone());
            }
            before = Some(latest.center);
        }
        if Instant::now() >= deadline {
            return Err(unexpected_screen(
                "The sort menu of the Following timeline was not recognized.",
            )
            .into());
        }
        cancel.sleep(SORT_MENU_INTERVAL)?;
    }
}

/// 一覧の表示を切り替えた時点
struct Switched {
    /// この時刻より後に出た要求だけを、切り替え後のものとして読む
    since: Instant,
    /// 切り替える直前の画面の一覧（DOM 方式が切り替え前の画面を読まないように比べる）
    before: Vec<String>,
    /// 最初のページの応答が終わる前に、続きのページの要求が出ていた
    skipped: bool,
}

/// 切り替える直前の画面の一覧を読む。前の切り替え（`previous` はその前の一覧）の描画が終わるまで、`limit` の間は
/// 待つ。`bool` は、`previous` から変わったか
fn screen_before_switch(
    page: &CdpPage,
    previous: &[String],
    limit: Duration,
    cancel: &CancelSignal,
) -> std::result::Result<(Vec<String>, bool), BrowserError> {
    let until = Instant::now() + wait_limit(limit);
    loop {
        let shown = dom_timeline::signature(page, cancel)?;
        let changed = previous.is_empty() || !shown.starts_with(previous);
        if (changed && !shown.is_empty()) || Instant::now() >= until {
            return Ok((shown, changed));
        }
        cancel.sleep(DOM_REREAD_INTERVAL)?;
    }
}

/// 「フォロー中」を最新順にする。選ばれているタブをもう一度押すと並べ替えのメニューが開く。既に最新順なら
/// メニューを閉じて `first` と `switched` を、人気順なら最新へ切り替えた後の最初の応答と切り替えの時点を返す。
/// メニューを持たないタブ（`aria-expanded` なし）の画面では何もしない
fn sort_by_latest(
    page: &CdpPage,
    observer: &mut NetworkObserver,
    first: Observation,
    switched: Switched,
    cancel: &CancelSignal,
) -> std::result::Result<(Observation, Switched), Fail> {
    // レート制限や失敗の応答なら、メニューを触らずに止める
    let unread = matches!(interpret(&first)?, Parsed::NoBody);
    // 印は遅れて付くことがあるので、短い間読み直してから「メニュー無し」と決める
    let deadline = Instant::now() + wait_limit(SORT_MARK_WAIT);
    let tab = loop {
        let view = script::collect(page, &ScriptOptions::default(), cancel)?;
        reject_human_check(&view)?;
        let tab = following_tab(&view.candidates)?;
        if tab.expanded.is_some() {
            break tab.clone();
        }
        if Instant::now() >= deadline {
            return Ok((first, switched));
        }
        cancel.sleep(SORT_MENU_INTERVAL)?;
    };
    let (before, changed) = screen_before_switch(page, &switched.before, DOM_SWITCH_WAIT, cancel)?;
    if unread && !changed {
        return Err(unexpected_screen(SCREEN_UNCHANGED).into());
    }
    let point = select::clickable_point(&tab)?;
    page.prepare_for_input(cancel)?;
    page.click_at(point.x, point.y, cancel)?;
    let latest = latest_option(page, cancel)?;
    if latest.checked == Some(true) {
        page.press_key("Escape", 27, cancel)?;
        return Ok((first, switched));
    }
    let point = select::clickable_point(&latest)?;
    // 人気順の応答を、切り替え後の応答と取り違えない
    drain(observer, page, cancel)?;
    let since = Instant::now();
    page.click_at(point.x, point.y, cancel)?;
    let (first, skipped) = following_response(
        page,
        observer,
        since,
        "Switching the Following timeline to the latest order could not be confirmed.",
        cancel,
    )?;
    let switched = Switched {
        since,
        before,
        skipped,
    };
    Ok((first, switched))
}

/// ホームを開いて「フォロー中」（タブ一覧の 2 番目）へ切り替え、最新順にして、切り替え後に出た HomeLatestTimeline の
/// 最初の応答と、最後に切り替えた時点を返す。
///
/// 本人確認でホームを開いたときに同じ操作の要求が先に出ていることがあるので、「出たことがある」ではなく、
/// 切り替えの操作より後（既に選ばれていて押さないときは、ホームを開く直前より後）に出た要求の観測だけを見る。
fn open_following_tab(
    page: &CdpPage,
    observer: &mut NetworkObserver,
    cancel: &CancelSignal,
) -> std::result::Result<(Observation, Switched), Fail> {
    let mut since = Instant::now();
    let mut before = Vec::new();
    observer.expect_loader(page.navigate(&urls::home_url(), cancel)?);
    // タブは遅れて描画されることがあるので、2 つ揃うまで読み直す（待つ間に観測は空にしない）
    let deadline = Instant::now() + wait_limit(TAB_SWITCH_WAIT);
    let second = loop {
        let view = script::collect(page, &ScriptOptions::default(), cancel)?;
        reject_human_check(&view)?;
        match following_tab(&view.candidates) {
            Ok(tab) => break tab.clone(),
            Err(e) if Instant::now() >= deadline => return Err(e),
            Err(_) => cancel.sleep(SORT_MENU_INTERVAL)?,
        }
    };
    let (first, skipped) = if second.selected != Some(true) {
        let point = select::clickable_point(&second)?;
        page.prepare_for_input(cancel)?;
        // 押す前に届いていたもの（ホームの HTML を含む）を、切り替え後の応答と取り違えない
        (before, _) = screen_before_switch(page, &[], SORT_MARK_WAIT, cancel)?;
        drain(observer, page, cancel)?;
        since = Instant::now();
        page.click_at(point.x, point.y, cancel)?;
        following_response(
            page,
            observer,
            since,
            "Switching to the Following timeline could not be confirmed.",
            cancel,
        )?
    } else {
        // 最初から選ばれていれば画面はもうフォロー中なので、検索・プロフィールと同じく画面の予備へ進める
        let first = first_observation(
            observer,
            page,
            FOLLOWING_OPERATIONS,
            since,
            wait_limit(FIRST_RESPONSE_WAIT),
            cancel,
        )?;
        (first, false)
    };
    let switched = Switched {
        since,
        before,
        skipped,
    };
    sort_by_latest(page, observer, first, switched, cancel)
}

fn read_following_tab(ctx: &ReadContext, reading: Run) -> Result<Outcome> {
    run(ctx, |page| {
        let mut observer = prepare(page, ctx, FOLLOWING_OPERATIONS)?;
        drain(&mut observer, page, ctx.cancel)?;
        observer.watch_documents();
        let started = Instant::now();
        let first = open_following_tab(page, &mut observer, ctx.cancel)?;
        collect_timeline(
            page,
            ctx,
            &mut observer,
            FOLLOWING_OPERATIONS,
            started,
            reading,
            Some(first),
        )
    })
}

// -------------------------------------------------------- 公開の入口 ----

/// `search_tweets`。出力は `{account, scope, keyword, startTime, endTime, tweets, hasNextPage, nextCursor, coverage}`
pub fn search_tweets(ctx: &ReadContext, req: &SearchRequest) -> Result<Value> {
    let conditions = req.conditions();
    let binding = Binding {
        tool: TOOL_SEARCH,
        account: ctx.account,
        user_name: ctx.user_name,
        conditions: &conditions,
    };
    let (boundary, until) = match &req.cursor {
        None => (None, req.end.as_ref().map(|e| e.0)),
        Some(c) => {
            let b = cursor::decode(c, &binding)?;
            // 固定投稿だけを返した位置はまだ先頭なので、期間を狭めない。ほかは、境界の秒に残りがありうるので 1 秒
            // 進め、既に返した側は ID で落とす
            let until = if b.pinned == Some(true) {
                req.end.as_ref().map(|e| e.0)
            } else {
                let resume = b.time.saturating_add(1);
                Some(req.end.as_ref().map_or(resume, |e| e.0.min(resume)))
            };
            (Some(b), until)
        }
    };
    let since = req.start.as_ref().map(|s| s.0);
    let mut response = if until.is_some_and(|u| since.is_some_and(|s| u <= s)) {
        let empty = Outcome {
            posts: Vec::new(),
            skipped_promoted: 0,
            scrolls: 0,
            reached_end: true,
            overflow: false,
            dom: false,
            boundary_missed: false,
            next: None,
        };
        page_json(ctx, &empty, req.limit, &binding)
    } else {
        let url = search_target(req, since, until);
        let out = read_url(ctx, SEARCH_OPERATIONS, &url, Run::new(req.limit, boundary))?;
        page_json(ctx, &out, req.limit, &binding)
    };
    response["scope"] = json!(req.scope());
    response["keyword"] = json!(req.keyword);
    response["startTime"] = json!(req.start.as_ref().map(|s| &s.1));
    response["endTime"] = json!(req.end.as_ref().map(|e| &e.1));
    Ok(response)
}

/// `get_my_posts`。出力は `{account, tweets, hasNextPage, nextCursor, coverage}`
pub fn get_my_posts(ctx: &ReadContext, req: &ProfileRequest) -> Result<Value> {
    let url = profile_target(ctx.user_name, req.include_replies)?;
    let conditions = cursor::condition_hash(
        TOOL_PROFILE,
        &[if req.include_replies {
            "replies"
        } else {
            "posts"
        }],
    );
    let binding = Binding {
        tool: TOOL_PROFILE,
        account: ctx.account,
        user_name: ctx.user_name,
        conditions: &conditions,
    };
    let boundary = resume(req.cursor.as_deref(), &binding)?;
    let out = read_url(ctx, PROFILE_OPERATIONS, &url, Run::new(req.limit, boundary))?;
    Ok(page_json(ctx, &out, req.limit, &binding))
}

/// `get_following_feed`。出力は `{account, tweets, hasNextPage, nextCursor, coverage}`
pub fn get_following_feed(ctx: &ReadContext, req: &FollowingRequest) -> Result<Value> {
    let conditions = cursor::condition_hash(TOOL_FOLLOWING, &[]);
    let binding = Binding {
        tool: TOOL_FOLLOWING,
        account: ctx.account,
        user_name: ctx.user_name,
        conditions: &conditions,
    };
    let boundary = resume(req.cursor.as_deref(), &binding)?;
    let out = read_following_tab(ctx, Run::new(req.limit, boundary))?;
    Ok(page_json(ctx, &out, req.limit, &binding))
}

/// 受け取った cursor の境界
fn resume(cursor_text: Option<&str>, binding: &Binding) -> Result<Option<Boundary>> {
    cursor_text.map(|c| cursor::decode(c, binding)).transpose()
}

/// `get_tweets`。出力は `{account, tweets, unfetchedIds, coverage:{source, skippedPromoted}}`。
/// 全体 90 秒を超えた分は `unfetchedIds`。見つからなかった ID は、削除と断定せず単に含めない
pub fn get_tweets(ctx: &ReadContext, req: &TweetsRequest) -> Result<Value> {
    let (posts, unfetched, dom) = run(ctx, |page| fetch_details(page, ctx, &req.ids))?;
    Ok(json!({
        "account": ctx.account,
        "tweets": posts.iter().map(Post::to_json).collect::<Vec<_>>(),
        "unfetchedIds": unfetched,
        "coverage": {"source": if dom { "dom" } else { "network" }, "skippedPromoted": 0},
    }))
}

fn fetch_details(
    page: &CdpPage,
    ctx: &ReadContext,
    ids: &[String],
) -> std::result::Result<(Vec<Post>, Vec<String>, bool), Fail> {
    let cancel = ctx.cancel;
    let mut observer = prepare(page, ctx, DETAIL_OPERATIONS)?;
    drain(&mut observer, page, cancel)?;
    observer.watch_documents();
    let deadline = Instant::now() + details_budget();
    let (mut posts, mut unfetched, mut dom) = (Vec::new(), Vec::new(), false);
    for (index, id) in ids.iter().enumerate() {
        cancel.check()?;
        if Instant::now() >= deadline {
            unfetched.push(id.clone());
            continue;
        }
        drain(&mut observer, page, cancel)?;
        let started = Instant::now();
        let left = deadline.saturating_duration_since(started);
        let mut loader = None;
        let loaded = page.navigate_within(&status_target(id)?, left, cancel, &mut loader);
        observer.expect_loader(loader);
        match loaded {
            Ok(()) => {}
            // 期限で読み込みを打ち切った。届いている応答を確かめてから、残りは未取得とする
            Err(BrowserError::Timeout(_)) if Instant::now() >= deadline => {
                let found = late_detail(page, &mut observer, id, started, cancel)?;
                let done = index + usize::from(found.is_some());
                posts.extend(found);
                unfetched.extend_from_slice(&ids[done..]);
                break;
            }
            Err(e) => return Err(e.into()),
        }
        let (detail, used_dom) = fetch_one(page, &mut observer, id, started, deadline, cancel)?;
        dom |= used_dom;
        match detail {
            Detail::Done(found) => posts.extend(found),
            Detail::OutOfTime => {
                unfetched.extend_from_slice(&ids[index..]);
                break;
            }
        }
    }
    Ok((posts, unfetched, dom))
}

/// 1 件の詳細読み取りの結果
enum Detail {
    /// 見つかった投稿（`None` は、時間内に確かめて無かった）
    Done(Option<Post>),
    /// 全体の期限で打ち切った（無いとは言えない）
    OutOfTime,
}

/// 読み込みを期限で打ち切った ID の、届いている応答を待たずに確かめる。レート制限は失敗、ほかは投稿があれば返す
fn late_detail(
    page: &CdpPage,
    observer: &mut NetworkObserver,
    id: &str,
    started: Instant,
    cancel: &CancelSignal,
) -> std::result::Result<Option<Post>, Fail> {
    observer.pump_queued(page, DETAIL_LATE_DRAIN, cancel)?;
    while let Some(obs) = wait_observation(
        observer,
        page,
        DETAIL_OPERATIONS,
        started,
        Duration::ZERO,
        cancel,
    )? {
        match interpret(&obs) {
            Ok(Parsed::Body(e)) => {
                if let Some(post) = e.posts.into_iter().find(|p| p.id == id) {
                    return Ok(Some(post));
                }
            }
            Err(e) if e.code == "RATE_LIMITED" => return Err(e.into()),
            _ => {}
        }
    }
    Ok(None)
}

/// 目的の投稿が無かったときの結果。人間チェックへ移されていたのなら、無いとは言わず失敗にする
fn not_found(
    page: &CdpPage,
    used_dom: bool,
    cancel: &CancelSignal,
) -> std::result::Result<(Detail, bool), Fail> {
    match shown_human_check(page, cancel) {
        Some(check) => Err(check.into()),
        None => Ok((Detail::Done(None), used_dom)),
    }
}

/// 1 件の投稿を、詳細の応答（無ければ DOM）から探す
fn fetch_one(
    page: &CdpPage,
    observer: &mut NetworkObserver,
    id: &str,
    started: Instant,
    deadline: Instant,
    cancel: &CancelSignal,
) -> std::result::Result<(Detail, bool), Fail> {
    let remaining = || deadline.saturating_duration_since(Instant::now());
    let mut cap = wait_limit(DETAIL_FIRST_WAIT);
    let mut used_dom = false;
    let mut first = true;
    loop {
        // `cut` は、待ちが全体の期限で短くなったか
        let left = remaining();
        let (wait, cut) = (cap.min(left), left < cap);
        let mut found = wait_observation(observer, page, DETAIL_OPERATIONS, started, wait, cancel)?;
        if found.is_none() && cut {
            observer.pump_queued(page, DETAIL_LATE_DRAIN, cancel)?;
            found = wait_observation(
                observer,
                page,
                DETAIL_OPERATIONS,
                started,
                Duration::ZERO,
                cancel,
            )?;
        }
        let obs = match found {
            Some(obs) => obs,
            None if first => match missing_observation(observer, page, started, cancel) {
                Ok(obs) => obs,
                Err(Fail::App(e)) if cut && e.code == "BROWSER_UNEXPECTED_SCREEN" => {
                    return Ok((Detail::OutOfTime, used_dom));
                }
                Err(Fail::Browser(BrowserError::Timeout(_))) if cut || remaining().is_zero() => {
                    return Ok((Detail::OutOfTime, used_dom));
                }
                Err(fail) => return Err(fail),
            },
            None if cut => return Ok((Detail::OutOfTime, used_dom)),
            None => return not_found(page, used_dom, cancel),
        };
        match interpret(&obs)? {
            Parsed::Body(e) => {
                if let Some(post) = e.posts.into_iter().find(|p| p.id == id) {
                    return Ok((Detail::Done(Some(post)), used_dom));
                }
            }
            Parsed::NoBody => {
                used_dom = true;
                // 描画は応答より遅れうるので、短い間読み直す
                let until = Instant::now() + wait_limit(DETAIL_SECOND_WAIT).min(remaining());
                loop {
                    let found = match dom_timeline::collect(page, cancel) {
                        Err(BrowserError::Timeout(_)) if cut || remaining().is_zero() => {
                            return Ok((Detail::OutOfTime, true));
                        }
                        found => found?,
                    };
                    if let Some(post) = found.into_iter().find(|p| p.id == id) {
                        return Ok((Detail::Done(Some(post)), true));
                    }
                    if Instant::now() >= until {
                        break;
                    }
                    cancel.sleep(DOM_REREAD_INTERVAL)?;
                }
            }
            // 存在しない・削除済み・凍結など。この ID は「見つからない」として次へ進む
            Parsed::ErrorsOnly => return not_found(page, used_dom, cancel),
        }
        first = false;
        cap = wait_limit(DETAIL_SECOND_WAIT);
    }
}

#[cfg(test)]
mod sim;

#[cfg(test)]
mod tests {
    use super::*;
    use std::time::Instant;

    fn post(id: &str) -> Post {
        Post {
            id: id.to_string(),
            ..Post::default()
        }
    }

    fn posts(ids: &[&str]) -> Vec<Post> {
        ids.iter().map(|i| post(i)).collect()
    }

    fn observation(status: Option<u16>, body: Option<Value>, failed: bool) -> Observation {
        Observation {
            request_id: "1".into(),
            kind: crate::browser::network::RequestKind::Graphql,
            operation: "SearchTimeline".into(),
            status,
            body,
            body_issue: None,
            continuation: Some(false),
            failed,
            overlapped: None,
            requested_at: Instant::now(),
            wall_time: None,
        }
    }

    fn invalid_search_code<T>(result: Result<T>) -> String {
        match result {
            Ok(_) => "accepted".to_string(),
            Err(e) => e.code.to_string(),
        }
    }

    mod validate_keyword {
        use super::*;

        fn code(keyword: &str) -> String {
            invalid_search_code(validate_keyword(keyword))
        }

        #[test]
        fn a_phrase_with_surrounding_spaces_is_trimmed() {
            assert_eq!(validate_keyword("  hello world ").unwrap(), "hello world");
        }

        #[test]
        fn an_empty_phrase() {
            assert_eq!(code(""), "INVALID_SEARCH");
        }

        #[test]
        fn a_phrase_of_spaces_only() {
            assert_eq!(code("   "), "INVALID_SEARCH");
        }

        #[test]
        fn a_double_quote() {
            assert_eq!(code("a\"b"), "INVALID_SEARCH");
        }

        #[test]
        fn a_backslash() {
            assert_eq!(code("a\\b"), "INVALID_SEARCH");
        }

        #[test]
        fn a_control_character() {
            assert_eq!(code("a\nb"), "INVALID_SEARCH");
        }

        #[test]
        fn a_unicode_line_separator() {
            assert_eq!(code("a\u{2028}b"), "INVALID_SEARCH");
        }

        #[test]
        fn a_unicode_paragraph_separator() {
            assert_eq!(code("a\u{2029}b"), "INVALID_SEARCH");
        }

        #[test]
        fn the_longest_phrase_of_512_characters() {
            assert_eq!(validate_keyword(&"x".repeat(512)).unwrap().len(), 512);
        }

        #[test]
        fn a_phrase_of_513_characters() {
            assert_eq!(code(&"x".repeat(513)), "INVALID_SEARCH");
        }

        #[test]
        fn multibyte_characters_count_in_utf16_units() {
            // 絵文字は UTF-16 で 2 単位。256 個でちょうど 512、257 個で超える
            assert_eq!(
                validate_keyword(&"😀".repeat(256)).unwrap().chars().count(),
                256
            );
            assert_eq!(code(&"😀".repeat(257)), "INVALID_SEARCH");
        }
    }

    mod search_time {
        use super::*;

        fn code(v: &Value) -> String {
            invalid_search_code(search_time(Some(v)))
        }

        #[test]
        fn an_offset_time_becomes_epoch_seconds_and_utc_text() {
            assert_eq!(
                search_time(Some(&json!("2026-10-01T00:00:00+09:00"))).unwrap(),
                Some((1_790_780_400, "2026-09-30T15:00:00Z".to_string()))
            );
        }

        #[test]
        fn a_utc_time() {
            assert_eq!(
                search_time(Some(&json!("2026-10-01T00:00:00Z"))).unwrap(),
                Some((1_790_812_800, "2026-10-01T00:00:00Z".to_string()))
            );
        }

        #[test]
        fn no_value() {
            assert_eq!(search_time(None).unwrap(), None);
        }

        #[test]
        fn a_null_value() {
            assert_eq!(search_time(Some(&Value::Null)).unwrap(), None);
        }

        #[test]
        fn a_date_without_a_time() {
            assert_eq!(code(&json!("2026-10-01")), "INVALID_SEARCH");
        }

        #[test]
        fn a_time_without_a_zone() {
            assert_eq!(code(&json!("2026-10-01T00:00:00")), "INVALID_SEARCH");
        }

        #[test]
        fn a_month_that_does_not_exist() {
            assert_eq!(code(&json!("2026-13-01T00:00:00Z")), "INVALID_SEARCH");
        }

        #[test]
        fn a_leap_second() {
            assert_eq!(code(&json!("2026-10-01T00:00:60Z")), "INVALID_SEARCH");
        }

        #[test]
        fn an_empty_string() {
            assert_eq!(code(&json!("")), "INVALID_SEARCH");
        }

        #[test]
        fn a_number() {
            assert_eq!(code(&json!(5)), "INVALID_SEARCH");
        }
    }

    mod search_request_from_input {
        use super::*;

        fn code(input: Value) -> String {
            invalid_search_code(SearchRequest::from_input(&input))
        }

        #[test]
        fn every_field_given() {
            let request = SearchRequest::from_input(&json!({
                "keyword": "rust",
                "scope": "following",
                "startTime": "2026-10-01T00:00:00Z",
                "endTime": "2026-10-02T00:00:00Z",
                "limit": 5,
                "cursor": "c",
            }))
            .unwrap();
            assert_eq!(
                (
                    request.keyword.as_str(),
                    request.following,
                    request.start,
                    request.end,
                    request.limit,
                    request.cursor,
                ),
                (
                    "rust",
                    true,
                    Some((1_790_812_800, "2026-10-01T00:00:00Z".to_string())),
                    Some((1_790_899_200, "2026-10-02T00:00:00Z".to_string())),
                    5,
                    Some("c".to_string()),
                )
            );
        }

        #[test]
        fn only_a_keyword_uses_the_defaults() {
            let request = SearchRequest::from_input(&json!({"keyword":"x"})).unwrap();
            assert_eq!(
                (
                    request.following,
                    request.start,
                    request.end,
                    request.limit,
                    request.cursor
                ),
                (false, None, None, DEFAULT_LIMIT, None)
            );
        }

        #[test]
        fn a_scope_that_is_not_all_or_following() {
            assert_eq!(
                code(json!({"keyword":"x","scope":"others"})),
                "INVALID_SEARCH"
            );
        }

        #[test]
        fn a_start_after_the_end() {
            assert_eq!(
                code(
                    json!({"keyword":"x","startTime":"2026-10-02T00:00:00Z","endTime":"2026-10-01T00:00:00Z"})
                ),
                "INVALID_SEARCH"
            );
        }

        #[test]
        fn a_start_equal_to_the_end() {
            assert_eq!(
                code(
                    json!({"keyword":"x","startTime":"2026-10-01T00:00:00Z","endTime":"2026-10-01T00:00:00Z"})
                ),
                "INVALID_SEARCH"
            );
        }

        #[test]
        fn an_empty_cursor() {
            assert_eq!(code(json!({"keyword":"x","cursor":""})), "INVALID_CURSOR");
        }

        #[test]
        fn a_limit_above_the_maximum() {
            assert_eq!(code(json!({"keyword":"x","limit":51})), "INVALID_INPUT");
        }
    }

    #[test]
    fn tweet_ids_are_deduplicated_in_order() {
        // スキーマは重複を検査しないので、ここだけが守る契約
        let t = TweetsRequest::from_input(&json!({"tweetIds":["1","2","1"]})).unwrap();
        assert_eq!(t.ids, ["1", "2"]);
    }

    #[test]
    fn schema_limit_maximum_matches_max_limit() {
        let definitions: Value =
            serde_json::from_str(include_str!("../tool-definitions.json")).unwrap();
        let mut seen = 0;
        for name in ["search_tweets", "get_my_posts", "get_following_feed"] {
            let tool = definitions
                .as_array()
                .unwrap()
                .iter()
                .find(|t| t["name"] == name)
                .unwrap();
            assert_eq!(
                tool["inputSchema"]["properties"]["limit"]["maximum"],
                json!(MAX_LIMIT),
                "{name}"
            );
            seen += 1;
        }
        assert_eq!(seen, 3);
    }

    fn code_of(result: Result<Parsed>) -> String {
        match result {
            Ok(_) => "accepted".to_string(),
            Err(e) => e.code.to_string(),
        }
    }

    fn body(value: Value) -> Observation {
        observation(Some(200), Some(value), false)
    }

    mod interpret {
        use super::*;

        #[test]
        fn a_timeline_body() {
            let ok = body(json!({"data": {"timeline": {"instructions": []}}}));
            assert!(matches!(interpret(&ok), Ok(Parsed::Body(_))));
        }

        #[test]
        fn a_body_of_an_unrecognized_shape_is_filled_in_from_the_dom() {
            let unrecognized = body(json!({"data": {}}));
            assert!(matches!(interpret(&unrecognized), Ok(Parsed::NoBody)));
        }

        #[test]
        fn a_body_that_could_not_be_read_is_filled_in_from_the_dom() {
            assert!(matches!(
                interpret(&observation(Some(200), None, false)),
                Ok(Parsed::NoBody)
            ));
        }

        #[test]
        fn an_errors_only_body() {
            let errors_only = body(json!({"errors":[{"code":131,"message":"x"}]}));
            assert!(matches!(interpret(&errors_only), Ok(Parsed::ErrorsOnly)));
        }

        #[test]
        fn the_last_success_status_299() {
            assert!(matches!(
                interpret(&observation(Some(299), None, false)),
                Ok(Parsed::NoBody)
            ));
        }

        #[test]
        fn http_429_is_rate_limited() {
            assert_eq!(
                code_of(interpret(&observation(Some(429), None, false))),
                "RATE_LIMITED"
            );
        }

        #[test]
        fn rate_limit_code_88_in_a_200_body() {
            let by_code = body(json!({"errors":[{"code":88,"message":"x"}]}));
            assert_eq!(code_of(interpret(&by_code)), "RATE_LIMITED");
        }

        #[test]
        fn rate_limit_text_in_any_case_in_a_200_body() {
            let by_text = body(json!({"errors":[{"message":"RATE LIMIT EXCEEDED for you"}]}));
            assert_eq!(code_of(interpret(&by_text)), "RATE_LIMITED");
        }

        #[test]
        fn the_first_non_success_status_300() {
            assert_eq!(
                code_of(interpret(&observation(Some(300), None, false))),
                "BROWSER_UNEXPECTED_SCREEN"
            );
        }

        #[test]
        fn a_failed_load() {
            assert_eq!(
                code_of(interpret(&observation(None, None, true))),
                "BROWSER_UNEXPECTED_SCREEN"
            );
        }

        #[test]
        fn a_failed_load_that_still_has_a_200_status() {
            assert_eq!(
                code_of(interpret(&observation(Some(200), None, true))),
                "BROWSER_UNEXPECTED_SCREEN"
            );
        }
    }

    /// 画面の一覧と応答の組み合わせ（`ads` は応答の広告の ID）
    #[test]
    fn every_post_on_screen_tells_the_first_page() {
        let post = |id: &str, original: Option<&str>| Post {
            id: id.into(),
            original: original.map(Into::into),
            ..Post::default()
        };
        let judge = |listed: &[&str], posts: Vec<Post>, ads: &[&str]| {
            let mut e = timeline::extract(&Value::Null);
            e.posts = posts;
            e.promoted_ids = ads.iter().map(|s| (*s).to_string()).collect();
            let listed: Vec<String> = listed.iter().map(|s| (*s).to_string()).collect();
            shows_first_page(&listed, &e)
        };
        let plain = |ids: &[&str]| ids.iter().map(|id| post(id, None)).collect::<Vec<_>>();
        let first = || plain(&["900", "899", "898"]);
        // 最初のページ
        assert_eq!(judge(&["900", "899"], first(), &[]), Some(true));
        assert_eq!(judge(&["ad", "900", "899"], first(), &["ad"]), Some(true));
        // 固定投稿は、応答では後ろにある
        let pinned = plain(&["900", "899", "850"]);
        assert_eq!(judge(&["850", "900"], pinned, &[]), Some(true));
        // 普通の投稿が、同じ応答の広告にも出ている
        let shown = ["900", "899", "898"];
        assert_eq!(judge(&shown, first(), &["900"]), Some(true));
        let reposted = vec![post("901", Some("777")), post("899", None)];
        assert_eq!(judge(&["777", "899"], reposted, &[]), Some(true));
        // 続きのページ: 1 件目が無い・1 件目だけがある（リポストの元・固定投稿の本来の位置・会話の親）
        let next = || plain(&["777", "896", "895"]);
        assert_eq!(judge(&["900", "899"], next(), &[]), Some(false));
        assert_eq!(judge(&["777", "899"], next(), &[]), Some(false));
        assert_eq!(judge(&["896", "899"], next(), &[]), Some(false));
        assert_eq!(judge(&["777", "899"], plain(&["777"]), &[]), Some(false));
        // 固定投稿と自分の投稿のリポストが、どちらも本来の位置にある
        let own = plain(&["870", "860", "850"]);
        assert_eq!(judge(&["850", "860", "899"], own, &[]), Some(false));
        // ID を読めない投稿は飛ばさない
        assert_eq!(judge(&["", "777"], next(), &[]), Some(false));
        assert_eq!(judge(&["900"], vec![], &[]), Some(false));
        // 決められない
        assert_eq!(judge(&["900"], first(), &[]), None);
        assert_eq!(judge(&["900", "900"], first(), &[]), None);
        assert_eq!(judge(&["ad"], first(), &["ad"]), None);
        assert_eq!(judge(&[], first(), &[]), None);
    }

    mod run_handle {
        use super::*;

        fn page(entries: Value) -> Observation {
            body(json!({"data": {"timeline": {"instructions": [
                {"type": "TimelineAddEntries", "entries": entries}
            ]}}}))
        }

        fn cursor_entry(value: &str) -> Value {
            json!([{"content": {"cursorType": "Bottom", "value": value}}])
        }

        #[test]
        fn an_empty_page_with_a_new_bottom_cursor_is_not_the_end() {
            let mut run = Run::new(5, None);
            run.handle(&page(cursor_entry("a"))).unwrap();
            assert_eq!(
                (run.reached_end, run.last_cursor.as_deref()),
                (false, Some("a"))
            );
        }

        #[test]
        fn an_empty_page_repeating_the_last_bottom_cursor_is_the_end() {
            let mut run = Run::new(5, None);
            run.handle(&page(cursor_entry("a"))).unwrap();
            run.handle(&page(cursor_entry("a"))).unwrap();
            assert!(run.reached_end);
        }

        #[test]
        fn an_empty_page_with_a_different_bottom_cursor_is_not_the_end() {
            let mut run = Run::new(5, None);
            run.handle(&page(cursor_entry("a"))).unwrap();
            run.handle(&page(cursor_entry("b"))).unwrap();
            assert_eq!(
                (run.reached_end, run.last_cursor.as_deref()),
                (false, Some("b"))
            );
        }

        #[test]
        fn an_empty_page_without_a_cursor_is_the_end() {
            let mut run = Run::new(5, None);
            run.handle(&page(json!([]))).unwrap();
            assert!(run.reached_end);
        }

        #[test]
        fn a_page_with_a_post_is_not_the_end() {
            let mut run = Run::new(5, None);
            let entry =
                json!([{"__typename": "Tweet", "rest_id": "7", "legacy": {"full_text": "t"}}]);
            run.handle(&page(entry)).unwrap();
            assert_eq!((run.reached_end, run.tape.count()), (false, 1));
        }

        #[test]
        fn a_page_with_only_an_ad_is_not_the_end() {
            let mut run = Run::new(5, None);
            let entry = json!([{
                "entryId": "promoted-1",
                "content": {"__typename": "Tweet", "rest_id": "8", "legacy": {}}
            }]);
            run.handle(&page(entry)).unwrap();
            assert_eq!((run.reached_end, run.skipped_promoted), (false, 1));
        }

        #[test]
        fn promoted_counts_add_up_across_batches() {
            let mut run = Run::new(5, None);
            run.take_page(Vec::new(), 1);
            run.take_page(Vec::new(), 2);
            assert_eq!(run.skipped_promoted, 3);
        }

        #[test]
        fn an_unrecognized_body_switches_to_the_dom_instead_of_ending() {
            let mut run = Run::new(5, None);
            run.handle(&body(json!({"data": {}}))).unwrap();
            assert_eq!((run.reached_end, run.dom), (false, true));
        }

        fn with_posts(ids: &[&str]) -> Observation {
            let entries: Vec<Value> = ids
                .iter()
                .map(|id| json!({"__typename": "Tweet", "rest_id": id, "legacy": {"full_text": "t"}}))
                .collect();
            page(json!(entries))
        }

        fn ids(out: &Outcome) -> Vec<&str> {
            out.posts.iter().map(|p| p.id.as_str()).collect()
        }

        #[test]
        fn an_unreadable_page_returns_only_the_responses_before_it() {
            for end in [false, true] {
                let mut run = Run::new(9, None);
                run.handle(&with_posts(&["9", "8", "7"])).unwrap();
                if end {
                    run.handle(&page(json!([]))).unwrap();
                }
                run.handle(&body(json!({"data": {}}))).unwrap();
                assert!(run.cut && !run.dom);
                let out = run.finish();
                assert_eq!((ids(&out), out.dom), (vec!["9", "8", "7"], false));
                assert!(!out.reached_end && out.next.is_some());
            }
        }

        #[test]
        fn responses_after_an_unreadable_first_page_are_not_mixed_with_the_screen() {
            let mut run = Run::new(9, None);
            for obs in [
                body(json!({"data": {}})),
                with_posts(&["5", "4"]),
                page(json!([])),
            ] {
                run.handle(&obs).unwrap();
            }
            assert!(run.dom && !run.cut && !run.reached_end);
            run.take_screen(posts(&["9", "8", "7"]), 0);
            assert!(run.cut);
            let out = run.finish();
            assert_eq!((ids(&out), out.dom), (vec!["9", "8", "7"], true));
            assert!(!out.reached_end && out.next.is_some());
        }

        #[test]
        fn an_unreadable_page_before_the_position_does_not_end_the_list() {
            let boundary = Boundary {
                oldest_id: "8".into(),
                order: Some("8".into()),
                top: Some("9".into()),
                pinned: Some(false),
                ..Boundary::default()
            };
            let mut run = Run::new(9, Some(boundary));
            run.handle(&with_posts(&["9", "8"])).unwrap();
            run.handle(&body(json!({"data": {}}))).unwrap();
            let out = run.finish();
            assert!(out.posts.is_empty() && out.boundary_missed && !out.reached_end);
        }

        #[test]
        fn an_errors_only_body_fails_the_read() {
            let mut run = Run::new(5, None);
            let errors_only = body(json!({"errors":[{"code":131,"message":"x"}]}));
            assert_eq!(
                run.handle(&errors_only).err().unwrap().code,
                "BROWSER_UNEXPECTED_SCREEN"
            );
        }

        #[test]
        fn a_rate_limited_response_fails_the_read() {
            let mut run = Run::new(5, None);
            let limited = observation(Some(429), None, false);
            assert_eq!(run.handle(&limited).err().unwrap().code, "RATE_LIMITED");
        }
    }

    mod page_json {
        use super::*;

        fn outcome(n: &[&str], reached_end: bool, overflow: bool, missed: bool) -> Outcome {
            Outcome {
                posts: posts(n),
                skipped_promoted: 2,
                scrolls: 3,
                reached_end,
                overflow,
                dom: false,
                boundary_missed: missed,
                next: n.last().map(|id| Boundary {
                    oldest_id: (*id).into(),
                    ..Boundary::default()
                }),
            }
        }

        fn binding() -> Binding<'static> {
            Binding {
                tool: TOOL_PROFILE,
                account: "main",
                user_name: "Alice",
                conditions: "h",
            }
        }

        fn page(out: &Outcome, limit: usize) -> Value {
            let host = BrowserHost::new(None);
            let cancel = CancelSignal::never();
            let kept = std::sync::Mutex::new(None);
            let ctx = ReadContext {
                host: &host,
                cancel: &cancel,
                account: "main",
                user_name: "Alice",
                verify_account: None,
                kept: &kept,
            };
            page_json(&ctx, out, limit, &binding())
        }

        #[test]
        fn the_end_of_the_timeline() {
            let v = page(&outcome(&["2", "1"], true, false, false), 20);
            assert_eq!(
                (
                    &v["hasNextPage"],
                    &v["nextCursor"],
                    &v["coverage"]["stoppedBy"],
                    &v["coverage"]["reachedEnd"],
                    &v["coverage"]["skippedPromoted"],
                    &v["coverage"]["source"],
                ),
                (
                    &json!(false),
                    &Value::Null,
                    &json!("end"),
                    &json!(true),
                    &json!(2),
                    &json!("network"),
                )
            );
        }

        #[test]
        fn the_limit_reached_gives_a_cursor_at_the_oldest_post() {
            let v = page(&outcome(&["2", "1"], false, false, false), 2);
            assert_eq!(
                (
                    &v["hasNextPage"],
                    &v["coverage"]["stoppedBy"],
                    &v["coverage"]["tweetContinuationAvailable"]
                ),
                (&json!(true), &json!("limit"), &json!(true))
            );
            let next = v["nextCursor"].as_str().unwrap();
            assert_eq!(cursor::decode(next, &binding()).unwrap().oldest_id, "1");
        }

        #[test]
        fn overflow_after_the_end_still_counts_as_the_limit() {
            let v = page(&outcome(&["2", "1"], true, true, false), 2);
            assert_eq!(
                (&v["hasNextPage"], &v["coverage"]["stoppedBy"]),
                (&json!(true), &json!("limit"))
            );
        }

        #[test]
        fn a_timeout_with_posts_has_a_next_page() {
            let v = page(&outcome(&["2", "1"], false, false, false), 20);
            assert_eq!(
                (
                    &v["hasNextPage"],
                    &v["coverage"]["stoppedBy"],
                    &v["coverage"]["reachedEnd"]
                ),
                (&json!(true), &json!("timeout"), &json!(false))
            );
        }

        #[test]
        fn a_timeout_without_posts_has_no_next_page() {
            let v = page(&outcome(&[], false, false, false), 20);
            assert_eq!(
                (
                    &v["hasNextPage"],
                    &v["nextCursor"],
                    &v["coverage"]["stoppedBy"]
                ),
                (&json!(false), &Value::Null, &json!("timeout"))
            );
        }

        #[test]
        fn a_boundary_that_was_not_reached() {
            let v = page(&outcome(&[], false, false, true), 20);
            assert_eq!(
                (
                    &v["hasNextPage"],
                    &v["nextCursor"],
                    &v["coverage"]["tweetContinuationUnavailableReason"],
                ),
                (&json!(true), &Value::Null, &json!("scroll_limit"))
            );
        }

        #[test]
        fn an_oldest_post_whose_id_cannot_make_a_cursor() {
            let v = page(&outcome(&["x"], false, false, false), 1);
            assert_eq!(
                (
                    &v["hasNextPage"],
                    &v["nextCursor"],
                    &v["coverage"]["tweetContinuationUnavailableReason"],
                ),
                (&json!(true), &Value::Null, &json!("cursor_unavailable"))
            );
        }

        #[test]
        fn posts_read_from_the_dom_report_the_dom_source() {
            let mut out = outcome(&["2"], true, false, false);
            out.dom = true;
            assert_eq!(page(&out, 20)["coverage"]["source"], "dom");
        }
    }
}
