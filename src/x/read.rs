//! 読み取り手順（検索・プロフィール・フォロー中・投稿 ID 指定）。
//!
//! 1 回の呼び出しは `BrowserHost::with_page(.., Purpose::Read, ..)` の中で完結する。
//! ページ自身が出した GraphQL 要求の応答と、ページの HTML に埋め込まれた最初の結果（`NetworkObserver`）を読み、
//! スクロールで続きを出させる。
//! 製品が X の内部 API を直接呼ぶことはなく、要求ヘッダー・Cookie も読まない。
//! 応答本文が取れないときだけ DOM 方式（`dom_timeline`）で補う。返す本文は信頼できない外部データ。
//!
//! 本人確認（`x::account_check`）は [`ReadContext::verify_account`] で受ける（`server` が必ず渡す）。
//! URL の組み立ては `x::urls` が正本。

use std::cmp::Ordering;
use std::collections::HashSet;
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
use crate::x::dom_timeline;
use crate::x::interactive::{self, KeptTab};
use crate::x::timeline::{
    self, DETAIL_OPERATIONS, FOLLOWING_OPERATIONS, Order, PROFILE_OPERATIONS, Post,
    SEARCH_OPERATIONS, compare_ids, is_post_id, parse_created_at,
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
/// DOM 方式の続きで、並び順が決まるまで手元に残す末尾の件数（会話の組の親の数の上限）
const DOM_TAIL: usize = 2;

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
/// 今の画面の高さ（定数）
const PAGE_HEIGHT: &str = "document.documentElement.scrollHeight";
/// 「Rate limit exceeded」の画面か（真偽だけを返す定数。本文は持ち出さない）
const RATE_LIMIT_PROBE: &str =
    r#"/rate limit exceeded/i.test((document.body && document.body.innerText) || "")"#;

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

// ------------------------------------------------------------ 収集の状態 ----

/// 続きの読み飛ばし規則
#[derive(Debug, Clone, PartialEq, Eq)]
enum Skip {
    Off,
    /// 検索の続き: 境界の ID 以上（既に返した側）を落とす
    AtOrAbove(String),
    /// プロフィール・フォロー中の続き: 境界の投稿まで読み飛ばす。
    /// 一覧は項目（組）の並び順（組の中の最大の ID）の降順で、組の中は古い順のことがあるので、
    /// 境界の投稿そのものを見るか、組の並び順が境界より小さくなったら通過とする
    UntilBoundary {
        id: String,
        /// 境界の投稿がいた組の並び順（分からなければ `None`）。組に新しい返信が付いて上へ動いた・
        /// 境界の投稿が消えた、を見分ける
        order: Option<String>,
        /// 上へ動いた組の中で境界の投稿を見たときの、その組の並び順
        moved: Option<String>,
        /// 境界より新しい組を見た（先頭の古い固定投稿を境界と取り違えない）
        newer_seen: bool,
        passed: bool,
    },
}

struct Collector {
    limit: usize,
    seen: HashSet<String>,
    posts: Vec<Post>,
    skipped_promoted: usize,
    /// 上限を超える投稿があった（続きがある）
    overflow: bool,
    skip: Skip,
    /// DOM 方式で境界を待つ間に、まだ並び順を決めていない末尾の投稿
    tail: Vec<Post>,
}

/// 並び順の比較に使う ID（分からなければ `None`）
fn order_key(post: &Post) -> Option<&str> {
    match &post.order {
        Order::Own => Some(&post.id),
        Order::Group(key) => Some(key),
        Order::Unknown => None,
    }
}

impl Collector {
    fn new(limit: usize, skip: Skip) -> Self {
        Collector {
            limit,
            seen: HashSet::new(),
            posts: Vec::new(),
            skipped_promoted: 0,
            overflow: false,
            skip,
            tail: Vec::new(),
        }
    }

    /// 画面から読んだ投稿を取り込む。境界を待つ間、画面の末尾の投稿は会話の親だけが見えている（後に続く
    /// 新しい返信がまだ描画されていない）ことがあるので、続きが見えるまで判定しない
    fn ingest_dom(&mut self, posts: Vec<Post>) {
        let mut all = self.join_tail(posts);
        if self.awaiting_boundary() {
            self.tail = all.split_off(all.len().saturating_sub(DOM_TAIL));
        }
        self.ingest(all, 0);
        if !self.awaiting_boundary() {
            self.settle();
        }
    }

    /// 残していた末尾の投稿を、後に続く `posts` の前へつなぐ
    fn join_tail(&mut self, posts: Vec<Post>) -> Vec<Post> {
        let mut all = std::mem::take(&mut self.tail);
        all.retain(|held| !posts.iter().any(|p| p.id == held.id));
        // 後に続く投稿の並び順で、組の順を決め直す
        let mut next = posts.iter().find_map(order_key).map(str::to_string);
        for held in all.iter_mut().rev() {
            let Some(own) = order_key(held).map(str::to_string) else {
                continue;
            };
            match &next {
                Some(newer) if compare_ids(newer, &own).is_gt() => {
                    held.order = Order::Group(newer.clone());
                }
                _ => next = Some(own),
            }
        }
        all.extend(posts);
        all
    }

    /// 残していた末尾の投稿を、後に続くものが無いと分かったので取り込む
    fn settle(&mut self) {
        let tail = std::mem::take(&mut self.tail);
        self.ingest(tail, 0);
    }

    fn ingest(&mut self, posts: Vec<Post>, promoted: usize) {
        self.skipped_promoted += promoted;
        for mut post in posts {
            if !self.seen.insert(post.id.clone()) || self.skipped(&mut post) {
                continue;
            }
            if self.posts.len() < self.limit {
                self.posts.push(post);
            } else {
                self.overflow = true;
            }
        }
    }

    /// 読み飛ばす投稿か。上へ動いた組から返す投稿は、次の続きのために、並び順を動く前のものへ戻す
    fn skipped(&mut self, post: &mut Post) -> bool {
        match &mut self.skip {
            Skip::Off => false,
            Skip::AtOrAbove(boundary) => compare_ids(&post.id, boundary) != Ordering::Less,
            Skip::UntilBoundary {
                id: boundary,
                order,
                moved,
                newer_seen,
                passed,
            } => {
                if *passed {
                    return false;
                }
                // 並び順が分からない投稿（リポストは元の投稿の ID）は、境界と同じ ID でも通過にしない
                let Some(key) = order_key(post) else {
                    return true;
                };
                if let Some(order) = order.as_deref() {
                    match compare_ids(key, order) {
                        // 組に新しい返信が付いて上へ動いた。組の中の、境界より後でまだ返していない分だけを返す
                        Ordering::Greater => {
                            *newer_seen = true;
                            // 境界の投稿が消えていても、組の最新だった投稿で同じ組と分かる
                            if post.id == *boundary || post.id == order {
                                *moved = Some(key.to_string());
                            }
                            if moved.as_deref() != Some(key)
                                || compare_ids(&post.id, boundary).is_le()
                                || compare_ids(&post.id, order).is_gt()
                            {
                                return true;
                            }
                            post.order = Order::Group(order.to_string());
                            return false;
                        }
                        // 境界の投稿が消えていても、同じ組の中で境界より後なら、まだ返していない
                        Ordering::Equal if compare_ids(&post.id, boundary).is_gt() => {
                            *passed = true;
                            return false;
                        }
                        _ => {}
                    }
                }
                if post.id == *boundary {
                    *passed = true;
                    return true;
                }
                match compare_ids(key, order.as_deref().unwrap_or(boundary)) {
                    Ordering::Greater => {
                        *newer_seen = true;
                        true
                    }
                    Ordering::Less if *newer_seen => {
                        *passed = true;
                        false
                    }
                    // 境界を含む組の、境界より前の投稿
                    Ordering::Equal | Ordering::Less => true,
                }
            }
        }
    }

    fn full(&self) -> bool {
        self.posts.len() >= self.limit
    }

    fn awaiting_boundary(&self) -> bool {
        matches!(self.skip, Skip::UntilBoundary { passed: false, .. })
    }

    /// 境界まで届かず、返せる投稿も無かったか。境界より新しい側を読んで末尾まで来たのなら、残りは無い
    fn boundary_missed(&self, reached_end: bool) -> bool {
        let read_to_end = reached_end
            && matches!(
                self.skip,
                Skip::UntilBoundary {
                    newer_seen: true,
                    ..
                }
            );
        self.awaiting_boundary() && self.posts.is_empty() && !read_to_end
    }

    /// 受け取った cursor の、組の並び順
    fn resumed_order(&self) -> Option<String> {
        match &self.skip {
            Skip::UntilBoundary { order, .. } => order.clone(),
            _ => None,
        }
    }
}

/// 一覧 1 回分の結果
struct Outcome {
    posts: Vec<Post>,
    skipped_promoted: usize,
    scrolls: usize,
    reached_end: bool,
    overflow: bool,
    dom: bool,
    /// 境界まで届かなかった
    boundary_missed: bool,
    /// 受け取った cursor の、組の並び順（応答から読んだもの）
    resumed_order: Option<String>,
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

/// 投稿の時刻（日時が無ければ ID（Snowflake）から）
fn post_time(post: &Post) -> i64 {
    post.created_at
        .as_deref()
        .and_then(parse_created_at)
        .or_else(|| {
            let id: u64 = post.id.parse().ok()?;
            i64::try_from((id >> 22).checked_add(1_288_834_974_657)? / 1000).ok()
        })
        .unwrap_or(0)
}

/// 並び順が分からない投稿（DOM 方式のリポストは元の投稿の ID）は、続きの境界にしない
fn next_boundary(out: &Outcome) -> Option<Boundary> {
    out.posts
        .last()
        .filter(|p| p.order != Order::Unknown)
        .map(|p| Boundary {
            oldest_id: p.id.clone(),
            time: post_time(p),
            // 画面から読んだ並び順は見えていた範囲の推定なので、受け取った cursor と同じときだけ渡す
            order: match &p.order {
                Order::Group(key) if !out.dom || out.resumed_order.as_ref() == Some(key) => {
                    Some(key.clone())
                }
                _ => None,
            },
        })
}

/// 一覧の応答 JSON。`has_next` は「まだ先がありうる」こと
fn page_json(ctx: &ReadContext, out: &Outcome, limit: usize, binding: &Binding) -> Value {
    let stopped_by = out.stopped_by(limit);
    let has_next = out.boundary_missed || (stopped_by != "end" && !out.posts.is_empty());
    let boundary = if has_next { next_boundary(out) } else { None };
    let next = boundary.and_then(|b| cursor::encode(binding, &b));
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

struct Run {
    collector: Collector,
    reached_end: bool,
    /// 画面からの読み取りを使った
    dom: bool,
    /// 最後に来たページの本文を読めていない（画面から補う）
    unread: bool,
    scrolls: usize,
    /// 直前に見た Bottom cursor
    last_cursor: Option<String>,
    /// 表示を切り替える前の画面の一覧（切り替えていない・切り替わりを確かめた後は空）
    before: Vec<String>,
}

impl Run {
    /// 今の画面から投稿を取り込む。切り替えの応答は描画より先に届きうるので、画面の一覧が切り替え前のものの
    /// ままの間は待つ。変わらなければ、切り替え前の投稿を返さずに止める。`except` にある投稿は取り込まない
    fn ingest_screen(
        &mut self,
        page: &CdpPage,
        except: &[Post],
        cancel: &CancelSignal,
    ) -> std::result::Result<(), Fail> {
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
        let mut shown = dom_timeline::collect(page, cancel)?;
        shown.retain(|p| !except.iter().any(|e| e.id == p.id));
        self.collector.ingest_dom(shown);
        Ok(())
    }

    /// 応答を取り込む。本文を読めないページの後に本文を読めたときは、画面に残っているのはその前のページの末尾なので、
    /// 並びが崩れないように先に取り込む
    fn receive(
        &mut self,
        obs: &Observation,
        page: &CdpPage,
        cancel: &CancelSignal,
    ) -> std::result::Result<(), Fail> {
        if self.unread
            && let Parsed::Body(e) = interpret(obs)?
            && !(e.posts.is_empty() && e.skipped_promoted == 0)
        {
            // 応答にもある投稿は、欄の揃った応答の方を使う
            self.ingest_screen(page, &e.posts, cancel)?;
        }
        Ok(self.handle(obs)?)
    }

    fn handle(&mut self, obs: &Observation) -> Result<()> {
        match interpret(obs)? {
            Parsed::Body(e) => {
                // 末尾: 正しい形で投稿も広告も 0 件、かつ Bottom cursor が無いか前回と同じ
                let empty = e.posts.is_empty() && e.skipped_promoted == 0;
                if empty && (e.bottom_cursor.is_none() || e.bottom_cursor == self.last_cursor) {
                    self.reached_end = true;
                }
                if e.bottom_cursor.is_some() {
                    self.last_cursor.clone_from(&e.bottom_cursor);
                }
                // 画面から読んで残していた分は、後に続く投稿と一緒に判定する
                let posts = if e.posts.is_empty() {
                    e.posts
                } else {
                    self.collector.join_tail(e.posts)
                };
                self.collector.ingest(posts, e.skipped_promoted);
                self.unread &= empty;
            }
            Parsed::NoBody => {
                self.dom = true;
                self.unread = true;
            }
            Parsed::ErrorsOnly => {
                return Err(unexpected_screen(
                    "The timeline response did not contain a timeline.",
                ));
            }
        }
        Ok(())
    }

    fn finish(self) -> Outcome {
        Outcome {
            boundary_missed: self.collector.boundary_missed(self.reached_end),
            resumed_order: self.collector.resumed_order(),
            overflow: self.collector.overflow,
            skipped_promoted: self.collector.skipped_promoted,
            posts: self.collector.posts,
            scrolls: self.scrolls,
            reached_end: self.reached_end,
            dom: self.dom,
        }
    }
}

/// スクロールの 1 周: 最下部へ送り、間隔の間に届く応答を取り込む。応答が来たか、画面の高さが変わったかを返す
fn scroll_once(
    run: &mut Run,
    observer: &mut NetworkObserver,
    page: &CdpPage,
    operations: &[&str],
    started: Instant,
    cancel: &CancelSignal,
) -> std::result::Result<bool, Fail> {
    let before = page.evaluate(SCROLL_TO_BOTTOM, cancel)?;
    run.scrolls += 1;
    let deadline = Instant::now() + wait_limit(SCROLL_INTERVAL);
    let mut responded = false;
    loop {
        let left = deadline.saturating_duration_since(Instant::now());
        if left.is_zero() {
            break;
        }
        match wait_observation(observer, page, operations, started, left, cancel)? {
            Some(o) => {
                responded = true;
                run.receive(&o, page, cancel)?;
            }
            None => break,
        }
    }
    if run.unread {
        run.ingest_screen(page, &[], cancel)?;
    }
    let after = page.evaluate(PAGE_HEIGHT, cancel)?;
    Ok(responded || after != before)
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
    collector: Collector,
    first: Option<(Observation, Switched)>,
) -> std::result::Result<Outcome, Fail> {
    let cancel = ctx.cancel;
    let (first, Switched { since, before }) = match first {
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
            },
        ),
    };
    let mut run = Run {
        collector,
        reached_end: false,
        dom: false,
        unread: false,
        scrolls: 0,
        last_cursor: None,
        before,
    };
    run.handle(&first)?;
    if run.unread {
        run.ingest_screen(page, &[], cancel)?;
    }
    let deadline = started + TIMELINE_BUDGET;
    let mut extra_wait_used = false;
    while !run.reached_end
        && !(run.collector.full() && !run.collector.awaiting_boundary())
        && run.scrolls < MAX_SCROLLS
        && Instant::now() < deadline
    {
        cancel.check()?;
        if !scroll_once(&mut run, observer, page, operations, since, cancel)? {
            // 次のページの要求が通信中なら、全体の時間の中で待つ。来なければ末尾とは言わない
            if observer.awaiting(operations, since) {
                let left = wait_limit(deadline.saturating_duration_since(Instant::now()));
                match wait_observation(observer, page, operations, since, left, cancel)? {
                    Some(o) => {
                        run.receive(&o, page, cancel)?;
                        if run.unread {
                            run.ingest_screen(page, &[], cancel)?;
                        }
                        continue;
                    }
                    None => break,
                }
            }
            // 0 件か境界の手前で、次のページの cursor がある（ネットワークの方式）間は、遅れて届くだけかもしれない。
            // 末尾と断定する前に 1 回だけ追加で待ち、それでも来なければ末尾とは言わない
            let pending = run.collector.posts.is_empty() || run.collector.awaiting_boundary();
            let cut_short = !run.unread && pending && run.last_cursor.is_some();
            if cut_short && !extra_wait_used {
                extra_wait_used = true;
                continue;
            }
            run.collector.settle();
            // DOM 方式で 1 件も取れていない間は、動きが無いだけでは末尾と断定しない
            run.reached_end = !cut_short && (!run.dom || !run.collector.posts.is_empty());
            break;
        }
    }
    if run.reached_end {
        run.collector.settle();
    }
    // 途中で人間チェックへ移されたのなら、末尾ではない（読めた分は返し、0 件なら本人が解く案内にする）
    if !run.collector.full()
        && let Some(check) = shown_human_check(page, cancel)
    {
        if run.collector.posts.is_empty() {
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
    collector: Collector,
) -> Result<Outcome> {
    run(ctx, |page| {
        let mut observer = prepare(page, ctx, operations)?;
        drain(&mut observer, page, ctx.cancel)?;
        observer.watch_documents();
        let started = Instant::now();
        observer.expect_loader(page.navigate(url, ctx.cancel)?);
        collect_timeline(
            page,
            ctx,
            &mut observer,
            operations,
            started,
            collector,
            None,
        )
    })
}

/// ホームのタブ一覧の 2 番目（フォロー中）
fn following_tab(candidates: &[Candidate]) -> std::result::Result<&Candidate, Fail> {
    select::find(candidates, &Query::new().role("tab").in_dialog(false))
        .get(1)
        .copied()
        .ok_or_else(|| unexpected_screen("The home timeline tabs were not found.").into())
}

/// `since` より後に出た「フォロー中」の要求の応答を待つ。来なければ `message` で止める
fn following_response(
    page: &CdpPage,
    observer: &mut NetworkObserver,
    since: Instant,
    message: &str,
    cancel: &CancelSignal,
) -> std::result::Result<Observation, Fail> {
    wait_observation(
        observer,
        page,
        FOLLOWING_OPERATIONS,
        since,
        wait_limit(TAB_SWITCH_WAIT),
        cancel,
    )?
    .ok_or_else(|| no_response(page, message, cancel))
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
    let first = following_response(
        page,
        observer,
        since,
        "Switching the Following timeline to the latest order could not be confirmed.",
        cancel,
    )?;
    Ok((first, Switched { since, before }))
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
    if second.selected != Some(true) {
        let point = select::clickable_point(&second)?;
        page.prepare_for_input(cancel)?;
        // 押す前に届いていたもの（ホームの HTML を含む）を、切り替え後の応答と取り違えない
        (before, _) = screen_before_switch(page, &[], SORT_MARK_WAIT, cancel)?;
        drain(observer, page, cancel)?;
        since = Instant::now();
        page.click_at(point.x, point.y, cancel)?;
    }
    let first = following_response(
        page,
        observer,
        since,
        "Switching to the Following timeline could not be confirmed.",
        cancel,
    )?;
    sort_by_latest(page, observer, first, Switched { since, before }, cancel)
}

fn read_following_tab(ctx: &ReadContext, collector: Collector) -> Result<Outcome> {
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
            collector,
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
    let (skip, until) = match &req.cursor {
        None => (Skip::Off, req.end.as_ref().map(|e| e.0)),
        Some(c) => {
            let b = cursor::decode(c, &binding)?;
            let resume = b.time.saturating_add(1);
            // 境界の秒に残りがありうるので 1 秒進め、既に返した側は ID で落とす
            (
                Skip::AtOrAbove(b.oldest_id),
                Some(req.end.as_ref().map_or(resume, |e| e.0.min(resume))),
            )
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
            resumed_order: None,
        };
        page_json(ctx, &empty, req.limit, &binding)
    } else {
        let url = search_target(req, since, until);
        let out = read_url(
            ctx,
            SEARCH_OPERATIONS,
            &url,
            Collector::new(req.limit, skip),
        )?;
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
    let skip = resume_skip(req.cursor.as_deref(), &binding)?;
    let out = read_url(
        ctx,
        PROFILE_OPERATIONS,
        &url,
        Collector::new(req.limit, skip),
    )?;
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
    let skip = resume_skip(req.cursor.as_deref(), &binding)?;
    let out = read_following_tab(ctx, Collector::new(req.limit, skip))?;
    Ok(page_json(ctx, &out, req.limit, &binding))
}

fn until_boundary(id: String, order: Option<String>) -> Skip {
    Skip::UntilBoundary {
        id,
        order,
        moved: None,
        newer_seen: false,
        passed: false,
    }
}

fn resume_skip(cursor_text: Option<&str>, binding: &Binding) -> Result<Skip> {
    Ok(match cursor_text {
        None => Skip::Off,
        Some(c) => {
            let b = cursor::decode(c, binding)?;
            until_boundary(b.oldest_id, b.order)
        }
    })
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

    fn ids(c: &Collector) -> Vec<&str> {
        c.posts.iter().map(|p| p.id.as_str()).collect()
    }

    fn observation(status: Option<u16>, body: Option<Value>, failed: bool) -> Observation {
        Observation {
            request_id: "1".into(),
            kind: crate::browser::network::RequestKind::Graphql,
            operation: "SearchTimeline".into(),
            status,
            body,
            body_issue: None,
            failed,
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
        fn a_server_error_status() {
            assert_eq!(
                code_of(interpret(&observation(Some(500), None, false))),
                "BROWSER_UNEXPECTED_SCREEN"
            );
        }

        #[test]
        fn a_forbidden_status() {
            assert_eq!(
                code_of(interpret(&observation(Some(403), None, false))),
                "BROWSER_UNEXPECTED_SCREEN"
            );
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

    mod collector {
        use super::*;

        #[test]
        fn duplicates_in_one_batch_are_dropped() {
            let mut c = Collector::new(5, Skip::Off);
            c.ingest(posts(&["5", "4", "4"]), 0);
            assert_eq!(ids(&c), ["5", "4"]);
        }

        #[test]
        fn a_post_seen_in_an_earlier_batch_is_dropped() {
            let mut c = Collector::new(5, Skip::Off);
            c.ingest(posts(&["5", "4"]), 0);
            c.ingest(posts(&["3", "5"]), 0);
            assert_eq!(ids(&c), ["5", "4", "3"]);
        }

        #[test]
        fn posts_beyond_the_limit_are_dropped_and_reported_as_overflow() {
            let mut c = Collector::new(2, Skip::Off);
            c.ingest(posts(&["5", "4", "3"]), 0);
            assert_eq!(
                (ids(&c), c.overflow, c.full()),
                (vec!["5", "4"], true, true)
            );
        }

        #[test]
        fn exactly_the_limit_is_not_an_overflow() {
            let mut c = Collector::new(2, Skip::Off);
            c.ingest(posts(&["5", "4"]), 0);
            assert_eq!(
                (ids(&c), c.overflow, c.full()),
                (vec!["5", "4"], false, true)
            );
        }

        #[test]
        fn promoted_counts_add_up_across_batches() {
            let mut c = Collector::new(2, Skip::Off);
            c.ingest(posts(&["5"]), 1);
            c.ingest(posts(&[]), 2);
            assert_eq!(c.skipped_promoted, 3);
        }

        #[test]
        fn a_search_resume_drops_the_boundary_and_newer_posts() {
            let mut c = Collector::new(5, Skip::AtOrAbove("100".into()));
            c.ingest(posts(&["101", "100", "99", "98"]), 0);
            assert_eq!(ids(&c), ["99", "98"]);
        }

        #[test]
        fn a_search_resume_compares_ids_numerically() {
            // 文字列順では "99" > "100" になるが、99 は境界 100 より古い
            let mut c = Collector::new(5, Skip::AtOrAbove("100".into()));
            c.ingest(posts(&["99"]), 0);
            assert_eq!(ids(&c), ["99"]);
        }

        fn until_100() -> Skip {
            until_boundary("100".into(), None)
        }

        #[test]
        fn a_boundary_resume_waits_while_only_newer_posts_arrive() {
            let mut c = Collector::new(5, until_100());
            c.ingest(posts(&["130", "120"]), 0);
            assert_eq!((c.posts.is_empty(), c.awaiting_boundary()), (true, true));
        }

        #[test]
        fn a_boundary_resume_keeps_the_posts_after_the_boundary() {
            let mut c = Collector::new(5, until_100());
            c.ingest(posts(&["130", "120"]), 0);
            c.ingest(posts(&["100", "90", "80"]), 0);
            assert_eq!((ids(&c), c.awaiting_boundary()), (vec!["90", "80"], false));
        }

        #[test]
        fn a_boundary_resume_restarts_at_the_first_older_post_when_the_boundary_is_gone() {
            let mut c = Collector::new(5, until_100());
            c.ingest(posts(&["130", "95", "90"]), 0);
            assert_eq!(ids(&c), ["95", "90"]);
        }

        #[test]
        fn a_pinned_old_post_at_the_top_is_not_taken_for_passing_the_boundary() {
            let mut c = Collector::new(5, until_100());
            c.ingest(posts(&["10", "130", "100", "90"]), 0);
            assert_eq!(ids(&c), ["90"]);
        }

        /// N300、会話の組 [P50（親）, R200（返信）]、A180、B170
        fn with_conversation() -> Vec<Post> {
            let mut all = posts(&["300", "50", "200", "180", "170"]);
            for post in &mut all[1..3] {
                post.order = Order::Group("200".into());
            }
            all
        }

        /// 1 回分の結果が作る cursor の境界から続ける
        fn resume(c: Collector, dom: bool) -> Option<Skip> {
            let mut run = super::run_handle::new_run();
            run.collector = c;
            run.dom = dom;
            next_boundary(&run.finish()).map(|b| until_boundary(b.oldest_id, b.order))
        }

        /// 組 [50, 200] に新しい返信 400 が付いて先頭へ動いた一覧
        fn moved_conversation(rest: &[&str]) -> Vec<Post> {
            let mut list = posts(&["50", "200", "400"]);
            for post in &mut list {
                post.order = Order::Group("400".into());
            }
            list.extend(posts(rest));
            list
        }

        #[test]
        fn a_moved_conversation_split_by_the_limit_continues_from_its_old_place() {
            for dom in [false, true] {
                let mut c = Collector::new(1, until_boundary("50".into(), Some("200".into())));
                c.ingest(moved_conversation(&["300", "180"]), 0);
                assert_eq!(ids(&c), ["200"]);
                let mut next = Collector::new(5, resume(c, dom).unwrap());
                next.ingest(moved_conversation(&["300", "180"]), 0);
                assert_eq!(ids(&next), ["180"], "{dom}");
            }
        }

        #[test]
        fn a_moved_conversation_is_recognized_after_its_boundary_post_is_deleted() {
            let mut list = moved_conversation(&["300", "180"]);
            list.remove(0);
            let mut c = Collector::new(5, until_boundary("50".into(), Some("200".into())));
            c.ingest(list, 0);
            assert_eq!(ids(&c), ["200", "180"]);
        }

        #[test]
        fn a_moved_conversation_without_older_posts_ends_the_list() {
            let mut c = Collector::new(5, until_boundary("200".into(), Some("200".into())));
            c.ingest(moved_conversation(&["300"]), 0);
            assert_eq!(
                (ids(&c), c.boundary_missed(true), c.boundary_missed(false)),
                (vec![], false, true)
            );
        }

        #[test]
        fn a_held_parent_takes_its_order_past_a_repost() {
            let mut c = Collector::new(5, until_100());
            c.ingest_dom(posts(&["300", "250", "50"]));
            let mut next = posts(&["20", "200", "180", "100", "90", "80"]);
            next[0].order = Order::Unknown;
            c.ingest_dom(next);
            assert_eq!(ids(&c), ["90", "80"]);
        }

        #[test]
        fn a_repost_of_the_boundary_post_does_not_pass_the_boundary() {
            let mut list = posts(&["100", "300", "250", "100", "90"]);
            list[0].order = Order::Unknown;
            let mut c = Collector::new(5, until_100());
            c.ingest(list, 0);
            assert_eq!(ids(&c), ["90"]);
        }

        /// 同じ一覧を、前の回の最後の投稿を境界にして読み直す
        fn pages(limit: usize) -> Vec<String> {
            let mut boundary: Option<Skip> = None;
            let mut seen = Vec::new();
            for _ in 0..6 {
                let mut c = Collector::new(limit, boundary.unwrap_or(Skip::Off));
                c.ingest(with_conversation(), 0);
                seen.extend(c.posts.iter().map(|p| p.id.clone()));
                if !c.overflow {
                    break;
                }
                boundary = resume(c, false);
            }
            seen
        }

        #[test]
        fn a_conversation_does_not_repeat_or_drop_posts_wherever_the_page_ends() {
            for limit in 1..=4 {
                assert_eq!(pages(limit), ["300", "50", "200", "180", "170"], "{limit}");
            }
        }

        #[test]
        fn a_deleted_boundary_is_passed_by_the_order_of_the_entry() {
            // 境界の 190 は消えている。組の親 50 は境界より小さいが、組の順は 200 なので通過にしない
            let mut c = Collector::new(5, until_boundary("190".into(), None));
            c.ingest(with_conversation(), 0);
            assert_eq!(ids(&c), ["180", "170"]);
        }

        #[test]
        fn a_deleted_boundary_inside_a_conversation_loses_nothing_after_it() {
            // 境界は組の親 60（組の順 200）で、消えている。まだ返していない 200 以降を返す
            let mut c = Collector::new(5, until_boundary("60".into(), Some("200".into())));
            c.ingest(with_conversation(), 0);
            assert_eq!(ids(&c), ["200", "180", "170"]);
        }

        #[test]
        fn a_conversation_moved_up_by_a_new_reply_does_not_restart_the_list_there() {
            // 境界は親 50（組の順 200）。新しい返信 400 が付いて組が先頭へ動いた
            let mut list = posts(&["50", "200", "400", "300", "180"]);
            for post in &mut list[..3] {
                post.order = Order::Group("400".into());
            }
            let mut c = Collector::new(5, until_boundary("50".into(), Some("200".into())));
            c.ingest(list, 0);
            assert_eq!(ids(&c), ["200", "180"]);
        }

        #[test]
        fn a_parent_at_the_bottom_of_the_screen_waits_for_its_newer_reply() {
            // 親 50 の返信 200 は、次に読んだ画面で初めて見える（1 回目の時点では組と分からない）
            let mut c = Collector::new(5, until_100());
            c.ingest_dom(posts(&["300", "250", "50"]));
            assert_eq!((ids(&c), c.tail.len()), (vec![], 2));
            c.ingest_dom(posts(&["200", "180", "100", "90", "80"]));
            assert_eq!((ids(&c), c.tail.len()), (vec!["90", "80"], 0));
        }

        #[test]
        fn the_last_posts_of_the_screen_count_once_nothing_follows() {
            let mut c = Collector::new(5, until_100());
            c.ingest_dom(posts(&["300", "90", "80"]));
            assert!(c.awaiting_boundary());
            c.settle();
            assert_eq!(ids(&c), ["90", "80"]);
        }

        #[test]
        fn a_post_of_unknown_order_does_not_pass_the_boundary() {
            let mut list = posts(&["130", "40", "100", "90"]);
            list[1].order = Order::Unknown;
            let mut c = Collector::new(5, until_100());
            c.ingest(list, 0);
            assert_eq!(ids(&c), ["90"]);
        }
    }

    mod run_handle {
        use super::*;

        pub(super) fn new_run() -> Run {
            Run {
                collector: Collector::new(5, Skip::Off),
                reached_end: false,
                dom: false,
                unread: false,
                scrolls: 0,
                last_cursor: None,
                before: Vec::new(),
            }
        }

        fn page(entries: Value) -> Observation {
            body(json!({"data": {"timeline": {"instructions": [
                {"type": "TimelineAddEntries", "entries": entries}
            ]}}}))
        }

        fn cursor_entry(value: &str) -> Value {
            json!([{"content": {"cursorType": "Bottom", "value": value}}])
        }

        #[test]
        fn posts_held_from_the_screen_are_judged_before_a_response_that_passes_the_boundary() {
            let mut run = new_run();
            run.collector.skip = until_boundary("100".into(), None);
            run.collector.ingest_dom(posts(&["300", "250", "240"]));
            let entries: Vec<Value> = ["230", "100", "90", "80"]
                .iter()
                .map(|id| json!({"__typename": "Tweet", "rest_id": id, "legacy": {"full_text": "t"}}))
                .collect();
            run.handle(&page(json!(entries))).unwrap();
            run.collector.ingest_dom(posts(&["250", "240", "90"]));
            let got: Vec<&str> = run.collector.posts.iter().map(|p| p.id.as_str()).collect();
            assert_eq!(got, ["90", "80"]);
        }

        #[test]
        fn an_empty_page_with_a_new_bottom_cursor_is_not_the_end() {
            let mut run = new_run();
            run.handle(&page(cursor_entry("a"))).unwrap();
            assert_eq!(
                (run.reached_end, run.last_cursor.as_deref()),
                (false, Some("a"))
            );
        }

        #[test]
        fn an_empty_page_repeating_the_last_bottom_cursor_is_the_end() {
            let mut run = new_run();
            run.handle(&page(cursor_entry("a"))).unwrap();
            run.handle(&page(cursor_entry("a"))).unwrap();
            assert!(run.reached_end);
        }

        #[test]
        fn an_empty_page_with_a_different_bottom_cursor_is_not_the_end() {
            let mut run = new_run();
            run.handle(&page(cursor_entry("a"))).unwrap();
            run.handle(&page(cursor_entry("b"))).unwrap();
            assert_eq!(
                (run.reached_end, run.last_cursor.as_deref()),
                (false, Some("b"))
            );
        }

        #[test]
        fn an_empty_page_without_a_cursor_is_the_end() {
            let mut run = new_run();
            run.handle(&page(json!([]))).unwrap();
            assert!(run.reached_end);
        }

        #[test]
        fn a_page_with_a_post_is_not_the_end() {
            let mut run = new_run();
            let entry =
                json!([{"__typename": "Tweet", "rest_id": "7", "legacy": {"full_text": "t"}}]);
            run.handle(&page(entry)).unwrap();
            assert_eq!((run.reached_end, run.collector.posts.len()), (false, 1));
        }

        #[test]
        fn a_page_with_only_an_ad_is_not_the_end() {
            let mut run = new_run();
            let entry = json!([{
                "entryId": "promoted-1",
                "content": {"__typename": "Tweet", "rest_id": "8", "legacy": {}}
            }]);
            run.handle(&page(entry)).unwrap();
            assert_eq!(
                (run.reached_end, run.collector.skipped_promoted),
                (false, 1)
            );
        }

        #[test]
        fn an_unrecognized_body_switches_to_the_dom_instead_of_ending() {
            let mut run = new_run();
            run.handle(&body(json!({"data": {}}))).unwrap();
            assert_eq!((run.reached_end, run.dom), (false, true));
        }

        #[test]
        fn only_a_page_with_content_ends_reading_the_screen() {
            let mut run = new_run();
            let steps = [
                (body(json!({"data": {}})), true),
                (page(json!([])), true),
                (
                    page(
                        json!([{"__typename": "Tweet", "rest_id": "7", "legacy": {"full_text": "t"}}]),
                    ),
                    false,
                ),
            ];
            for (obs, unread) in steps {
                run.handle(&obs).unwrap();
                assert_eq!(run.unread, unread);
            }
        }

        #[test]
        fn an_errors_only_body_fails_the_read() {
            let mut run = new_run();
            let errors_only = body(json!({"errors":[{"code":131,"message":"x"}]}));
            assert_eq!(
                run.handle(&errors_only).err().unwrap().code,
                "BROWSER_UNEXPECTED_SCREEN"
            );
        }

        #[test]
        fn a_rate_limited_response_fails_the_read() {
            let mut run = new_run();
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
                resumed_order: None,
            }
        }

        #[test]
        fn a_post_of_unknown_order_does_not_become_the_boundary() {
            let mut out = outcome(&["300", "20"], false, true, false);
            out.posts[1].order = Order::Unknown;
            assert_eq!(next_boundary(&out), None);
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

    mod post_time {
        use super::*;

        #[test]
        fn a_post_with_a_created_at() {
            let mut p = post("1");
            p.created_at = Some("Wed Oct 10 20:19:24 +0000 2018".into());
            assert_eq!(post_time(&p), 1_539_202_764);
        }

        #[test]
        fn a_post_without_a_created_at_uses_the_snowflake_id() {
            assert_eq!(post_time(&post("1")), 1_288_834_974);
        }

        #[test]
        fn a_created_at_that_does_not_parse_uses_the_snowflake_id() {
            let mut p = post("1");
            p.created_at = Some("yesterday".into());
            assert_eq!(post_time(&p), 1_288_834_974);
        }
    }
}
