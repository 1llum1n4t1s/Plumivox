//! 投稿の手順（設計 §3）。1回の `BrowserHost::with_page(.., Purpose::Post, ..)` の中で完結する。
//!
//! 流れ: ネットワーク観測を始める → ホームへ移動 → 本人確認 → 投稿欄へ入力して照合 → 画像を添付して完了を確認
//! → 想定外の覆いが無いことを確認（ここまでが [`prepare`]。クリック前なので `postAttempted: false`）
//! → 投稿ボタンを1つに絞って、`mousePressed` の直前に印を立ててクリックを1回だけ送る
//! → `CreateTweet` の応答で判定する（[`submit`]。クリック後はタブを移動・再読込しない）。
//!
//! 呼び方（S7 の `server.rs`）: 冷却ガードの `acquire` の後、`spawn_blocking` の中で [`publish`] を呼び、
//! 戻り値の [`PostRun::record`] が真なら `finish(guard, result)`、偽なら `release(guard)`（記録しない）。
//! 投稿を自動再試行しない。画像のアップロードも再試行しない。

use std::cell::Cell;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use serde_json::{Value, json};
use unicode_normalization::UnicodeNormalization;

use crate::browser::BrowserError;
use crate::browser::cancel::CancelSignal;
use crate::browser::cdp::DEFAULT_TIMEOUT;
use crate::browser::host::{BrowserHost, Purpose};
use crate::browser::human;
use crate::browser::network::{
    NetworkObserver, Observation, RequestKind, UPLOAD_FINALIZE, UPLOAD_INIT, UPLOAD_STATUS,
};
use crate::browser::page::CdpPage;
use crate::browser::script::{self, Candidate, PageView, Point, ScriptOptions};
use crate::browser::select::{
    Query, SelectError, check_same_hit, clickable_point, find, select_one,
};
use crate::error::AppError;
use crate::storage::{checked_directory, is_link, new_private_file, private_directory};
use crate::x::account_check::{self, SETTLE_WAIT};
use crate::x::compose::{Attachment, MediaKind, ValidatedPost, is_upload_stage};
use crate::x::interactive::{self, Claimed, KeptTab};
use crate::x::outcome;
use crate::x::urls;

/// 改行の前に、候補（typeahead）が開くのを待つ時間と、その間隔・本文全体での合計の上限
const SUGGESTION_WAIT: Duration = Duration::from_millis(600);
const SUGGESTION_POLL: Duration = Duration::from_millis(100);
const SUGGESTION_WAIT_TOTAL: Duration = Duration::from_secs(8);

/// 投稿欄の testid
pub const COMPOSER_TESTID: &str = "tweetTextarea_0";
/// 投稿ボタンの testid（ホームのインライン欄 / 作成画面）
pub const POST_BUTTON_TESTIDS: [&str; 2] = ["tweetButtonInline", "tweetButton"];
/// 画像の入力欄を返す式（要素そのもの。パスは CDP の引数で渡す）。投稿欄（`page_script.js` の
/// `findComposerRoots` と同じ範囲）の中の `fileInput` がちょうど 1 つのときだけ返し、それ以外は `null`
/// （ファイルを選ばずに止まる）
const FILE_INPUT_EXPRESSION: &str = r#"(function () {
  var roots = [];
  var areas = document.querySelectorAll('[data-testid^="tweetTextarea_"]');
  for (var a = 0; a < areas.length; a++) {
    var node = areas[a].parentElement;
    while (node && node !== document.body) {
      if (node.querySelector('[data-testid="tweetButton"],[data-testid="tweetButtonInline"]')) {
        roots.push(node);
        break;
      }
      node = node.parentElement;
    }
  }
  var found = [];
  var inputs = document.querySelectorAll('input[data-testid="fileInput"]');
  for (var i = 0; i < inputs.length; i++) {
    for (var r = 0; r < roots.length; r++) {
      if (roots[r].contains(inputs[i])) {
        found.push(inputs[i]);
        break;
      }
    }
  }
  return found.length === 1 ? found[0] : null;
})()"#;

/// 投稿欄が現れるまで待つ上限
const COMPOSER_WAIT: Duration = Duration::from_secs(15);
/// 添付（画像・動画）が終わるまで待つ上限
/// （投稿の全体を MCP の呼び出しの上限 120 秒未満に収め、成功後の切断による二重投稿を避ける）
const UPLOAD_WAIT: Duration = Duration::from_secs(60);
/// upload の要求が見えないまま添付の枠だけが出て投稿ボタンが押せる状態が続いたら失敗にするまでの猶予
const UPLOAD_GRACE: Duration = Duration::from_secs(15);
/// 溜まった Network イベントを空にする 1 回あたりの予算
const QUEUE_BUDGET: Duration = Duration::from_secs(2);
/// クリックの後、`CreateTweet` の応答を待つ上限
const RESPONSE_WAIT: Duration = Duration::from_secs(30);
/// 本文が読めないときに、トーストを探す上限
const TOAST_WAIT: Duration = Duration::from_secs(5);
const POLL: Duration = Duration::from_millis(400);
/// クリック前の確認（本文の一致・投稿ボタンが押せる）が整うまで待つ上限
const SETTLE_BEFORE_CLICK: Duration = Duration::from_secs(8);
/// 呼び出しの開始から、投稿ボタンを押してよい最後の時刻まで（クリックの後の応答待ち 30 秒と後始末の余裕を残す。
/// 呼び出し全体は 120 秒未満に収める）
const CLICK_LIMIT: Duration = Duration::from_secs(75);
/// 呼び出しの開始から、トーストを探し終えるまで（残りは後始末に使う）
const TOTAL_LIMIT: Duration = Duration::from_secs(110);
/// 画面の候補の上限（スクリプト側の最大）。超えたら覆いを見落とすので止める
const CANDIDATE_LIMIT: u32 = 1500;
/// 投稿欄の値を読む上限（文字数）
const VALUE_MAX: u32 = crate::x::compose::MAX_TEXT_UNITS as u32;

const STAGE_PREPARE: &str = "browser_prepare";

/// 拒否文面の記録用に、X の拒否応答の伏字済みの欄を集める入れ物。
///
/// 利用者が CLI で期限付きに有効にしているときだけ、呼び出し側（`server.rs`）が作って渡す。
/// 元はブラウザが受け取った `CreateTweet`・upload の応答の本文（`errors[].message` など）だけで、
/// 要求ヘッダー・Cookie・投稿の本文そのものは入れない。伏字は [`crate::api_rejection::capture`]。
#[derive(Clone)]
pub struct RejectionSink(Arc<SinkInner>);

struct SinkInner {
    /// 既知の値（本人のユーザー名など。伏字で完全一致を伏せる）
    known: Vec<String>,
    /// 投稿の本文（完全一致と共通の断片を伏せる）
    post_text: String,
    captured: Mutex<Vec<CapturedRejection>>,
}

/// 集めた 1 件（どの要求の応答か・HTTP 状態・伏字済みの欄）
#[derive(Clone)]
pub(crate) struct CapturedRejection {
    /// `post_creation`（CreateTweet）か `image_upload`・`video_upload`（upload.x.com）
    pub(crate) stage: &'static str,
    pub(crate) http_status: u16,
    pub(crate) capture: crate::api_rejection::RejectionCapture,
}

impl RejectionSink {
    pub(crate) fn new(known: Vec<String>, post_text: String) -> Self {
        Self(Arc::new(SinkInner {
            known,
            post_text,
            captured: Mutex::new(Vec::new()),
        }))
    }

    /// X の拒否応答の本文から伏字済みの欄を作って保持する。読める欄が無ければ何もしない
    fn record(&self, stage: &'static str, http_status: u16, body: Option<&Value>) {
        let Some(body) = body.filter(|b| b.is_object()) else {
            return;
        };
        let known: Vec<&str> = self.0.known.iter().map(String::as_str).collect();
        let capture = crate::api_rejection::capture(body, &known, Some(&self.0.post_text));
        if capture.is_empty() {
            return;
        }
        if let Ok(mut list) = self.0.captured.lock() {
            list.push(CapturedRejection {
                stage,
                http_status,
                capture,
            });
        }
    }

    /// 集めた欄を取り出す（空にする）
    pub(crate) fn take(&self) -> Vec<CapturedRejection> {
        self.0
            .captured
            .lock()
            .map(|mut list| std::mem::take(&mut *list))
            .unwrap_or_default()
    }
}

impl std::fmt::Debug for RejectionSink {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("RejectionSink(<redacted>)")
    }
}

/// 投稿のツール呼び出し 1 回の期限（起点はロック待ちより前の呼び出し開始）。投稿全体を MCP の呼び出しの
/// 上限 120 秒未満に収める
#[derive(Debug, Clone, Copy)]
pub struct PostDeadline {
    /// これ以降は投稿ボタンを押さない
    click_by: Instant,
    /// クリックの後のトーストの待ちはここまで
    end: Instant,
}

impl PostDeadline {
    pub fn start(started: Instant) -> Self {
        Self {
            click_by: started + click_limit(),
            end: started + TOTAL_LIMIT,
        }
    }

    fn expired(&self, now: Instant) -> bool {
        now >= self.click_by
    }

    /// クリック前の待ちの終わり（`wait` と、押してよい最終時刻の早い方）
    fn before_click(&self, now: Instant, wait: Duration) -> Instant {
        (now + wait).min(self.click_by)
    }

    /// クリックの後のトーストを探す時間
    fn toast_wait(&self, now: Instant) -> Duration {
        TOAST_WAIT.min(self.end.saturating_duration_since(now))
    }

    /// 期限を過ぎて打ち切った待ちの失敗は、時間内に終わらなかった失敗にする（利用者の取消はそのまま）
    fn explain(&self, error: AppError, cancel: &CancelSignal, now: Instant) -> AppError {
        let cut = matches!(
            error.code.as_str(),
            "BROWSER_CANCELLED" | "BROWSER_TIMEOUT" | "BROWSER_BUSY" | "BROWSER_UNEXPECTED_SCREEN"
        );
        if cut && self.expired(now) && !cancel.is_cancelled() {
            out_of_time()
        } else {
            error
        }
    }
}

fn out_of_time() -> AppError {
    AppError::new(
        "BROWSER_TIMEOUT",
        "The post could not be prepared within the time limit, so nothing was posted.",
    )
}

/// 投稿の依頼
#[derive(Debug, Clone, Copy)]
pub struct PostRequest<'a> {
    /// この呼び出しの期限
    pub deadline: PostDeadline,
    /// 拒否文面の記録用の入れ物（記録が有効なときだけ）
    pub rejection: Option<&'a RejectionSink>,
    /// 設定の X ユーザー名（プロファイルと本人確認に使う）
    pub user_name: &'a str,
    /// 検証済みの本文・画像（`compose::validate` の結果）
    pub post: &'a ValidatedPost,
    /// 画像の一時フォルダーを作る場所（状態ルートの中。作成・削除は製品が行う）
    pub staging_root: &'a Path,
}

/// [`publish`] の結果
#[derive(Debug)]
pub struct PostRun {
    /// 成功の値（`tweetId`・`url`・`weightedLength`・`confirmedBy`。`account` は呼び出し側が足す）か、固定の欄つきの失敗
    pub result: Result<Value, AppError>,
    /// 冷却ガードへ `finish(result)` で渡すか。偽ならクリックも画像の送信もしていないので `release` する
    pub record: bool,
    /// 固定手順が想定外の画面で止まったとき（クリック前）に残したタブ。`browser_snapshot` で見て続けられる
    pub kept: Option<KeptTab>,
    /// 残したタブが止まった時点のページのパス（再開時に、今のパスと照合する。`kept` があるときだけ）
    pub kept_path: Option<String>,
    /// [`resume`] で、ホストが借りたタブを閉じ終えた（呼び出し側は、ロックを取り直して閉じない）
    pub tab_closed: bool,
}

/// 準備が終わった投稿（クリック前。同じ `with_page` の中で [`submit`] へ渡す）
pub struct PreparedPost {
    user_name: String,
    weighted: usize,
    uploads: usize,
    kind: MediaKind,
    /// 投稿欄の照合に使う本文（ログ・応答へ出さない）
    text: String,
    observer: NetworkObserver,
    rejection: Option<RejectionSink>,
    deadline: PostDeadline,
    // 送信が終わるまで添付の一時フォルダーを保つ（手放すと消す）
    _staged: Option<StagedFiles>,
}

/// 一時フォルダーの添付（手放すと消す）
struct StagedFiles {
    dir: PathBuf,
}

impl Drop for StagedFiles {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.dir);
    }
}

/// 強制終了で残った添付の一時フォルダー（`uploads\upload-*`）のうち、リンクでない実フォルダーだけを消す。
/// 同じユーザー名の投稿の排他（冷却ガード）を取った後で呼ぶ。中のリンクはたどらず（`remove_dir_all`）、
/// 消せなくても投稿は止めない
pub fn remove_stale_uploads(profile: &Path) {
    let Ok(Some(uploads)) = checked_directory(profile, "uploads", false) else {
        return;
    };
    for entry in std::fs::read_dir(uploads).into_iter().flatten().flatten() {
        let path = entry.path();
        if entry.file_name().to_string_lossy().starts_with("upload-")
            && std::fs::symlink_metadata(&path).is_ok_and(|meta| meta.is_dir() && !is_link(&meta))
        {
            let _ = std::fs::remove_dir_all(&path);
        }
    }
}

/// 呼び出しの開始から、投稿ボタンを押してよい最後の時刻まで。試験用ビルドだけが環境変数で短くできる
fn click_limit() -> Duration {
    #[cfg(feature = "test-fixture")]
    if let Some(limit) = crate::test_support::env_ms("PLUMIVOX_POST_CLICK_LIMIT_MS") {
        return limit;
    }
    CLICK_LIMIT
}

/// クリックの後に応答を待つ時間。試験用ビルドだけが環境変数で短くできる（応答なしの場面を待たせないため）
fn response_wait() -> Duration {
    #[cfg(feature = "test-fixture")]
    if let Some(wait) = crate::test_support::env_ms("PLUMIVOX_POST_RESPONSE_WAIT_MS") {
        return wait;
    }
    RESPONSE_WAIT
}

/// 添付を待つ上限。試験用ビルドだけが環境変数で短くできる（時間切れの場面を待たせないため）
fn upload_wait() -> Duration {
    #[cfg(feature = "test-fixture")]
    if let Some(wait) = crate::test_support::env_ms("PLUMIVOX_POST_UPLOAD_WAIT_MS") {
        return wait;
    }
    UPLOAD_WAIT
}

/// upload の要求が見えないまま添付の枠だけが出たとき、失敗にするまでの猶予（上限は `upload_wait` まで）。
/// 試験用ビルドだけが環境変数で短くできる
fn upload_grace() -> Duration {
    #[cfg(feature = "test-fixture")]
    let grace =
        crate::test_support::env_ms("PLUMIVOX_POST_UPLOAD_GRACE_MS").unwrap_or(UPLOAD_GRACE);
    #[cfg(not(feature = "test-fixture"))]
    let grace = UPLOAD_GRACE;
    grace.min(upload_wait())
}

/// 準備から送信までを、1回のブラウザ操作の中で行う
pub fn publish(host: &BrowserHost, request: &PostRequest, cancel: &CancelSignal) -> PostRun {
    let bounded = cancel.until(request.deadline.click_by);
    let launched = host.with_page_kept(request.user_name, Purpose::Post, &bounded, |page| {
        Ok(keep_if_stuck(page, run(page, request, cancel), cancel))
    });
    launched.unwrap_or_else(|e| before_page(e, &request.deadline, cancel))
}

/// ページの操作を始める前の失敗（起動・ロック待ち・接続）。何も送っていない
fn before_page(e: BrowserError, deadline: &PostDeadline, cancel: &CancelSignal) -> PostRun {
    PostRun {
        result: Err(tag_prepare(
            deadline.explain(e.into(), cancel, Instant::now()),
            STAGE_PREPARE,
            0,
        )),
        record: false,
        kept: None,
        kept_path: None,
        tab_closed: false,
    }
}

/// 想定外の画面で止まった（クリック前・画像送信前）なら、タブを残す。
/// 止まった時点のパスも覚える（取れなければ、再開で照合できないので残さない）
fn keep_if_stuck(
    page: &CdpPage,
    mut run: PostRun,
    cancel: &CancelSignal,
) -> (PostRun, Option<Duration>) {
    if should_keep(&run) {
        run.kept = interactive::keep_tab(page, &POST_BUTTON_TESTIDS, cancel);
        run.kept_path = script::collect(page, &ScriptOptions::default(), cancel)
            .ok()
            .map(|view| view.page.path);
        if run.kept_path.is_none() {
            run.kept = None;
        }
    }
    let ttl = run.kept.as_ref().map(|_| interactive::idle_ttl());
    (run, ttl)
}

/// タブを残すか: 想定外の画面（`BROWSER_UNEXPECTED_SCREEN`）で、クリックも添付の選択もしていない。
/// ファイルを選んだ後（添付の段階）の失敗は、送信を観測できていなくても残さない（X が受け取ったか分からず、
/// 再開でアップロードの完了を確かめられないため。冷却の記録は `record` のまま、送れた数で決める）
fn should_keep(run: &PostRun) -> bool {
    !run.record
        && run.result.as_ref().is_err_and(|e| {
            e.code == "BROWSER_UNEXPECTED_SCREEN"
                && e.details["postAttempted"] == false
                // 添付に対応していない画面は、残したタブでも続けられない
                && e.details["attachmentsSupported"] != false
                && !e.details["stage"].as_str().is_some_and(is_upload_stage)
        })
}

/// 開いたページで、準備と送信を続けて行う
pub fn run(page: &CdpPage, request: &PostRequest, cancel: &CancelSignal) -> PostRun {
    let result = prepare(page, request, cancel).and_then(|prepared| submit(page, prepared, cancel));
    finished(result)
}

fn finished(result: Result<Value, AppError>) -> PostRun {
    PostRun {
        record: should_record(&result),
        result,
        kept: None,
        kept_path: None,
        tab_closed: false,
    }
}

/// 残したタブで投稿を続ける（`post_tweet` に `browserSession` と `submitRef` が渡されたとき）。
/// `stopped_path` は止まった時点のパス（[`PostRun::kept_path`]）。
/// タブが無ければ `None`。クリックは [`submit`] の1回だけで、冷却ガードの `acquire` は呼び出し側が済ませている。
///
/// 再開の条件（呼び順。どれかが外れたら、クリックも画像の送信もせずに止まる）:
/// 1. 覆い（ダイアログ・シート）が無い
/// 2. 本人確認: 設定のユーザー名でログイン中（別アカウントは `ACCOUNT_MISMATCH`、それ以外は `SESSION_REQUIRED`）
/// 3. 許可された場所で、パスが `/home`（大文字小文字は区別しない）かつ止まった時点のパスと同じ
/// 4. `submitRef` が、投稿欄の中の唯一の投稿ボタンを指している
/// 5. 投稿欄に添付が無い（添付済みの投稿欄は、アップロードの完了を確かめられないので断る）
/// 6. 本文の一致（空なら入力）。添付が要る投稿はここで添付し、完了を確かめる
/// 7. クリックの直前に、添付の枚数が画像・動画の数と等しい（[`submit`]）
pub fn resume(
    host: &BrowserHost,
    request: &PostRequest,
    claimed: &Claimed,
    submit_ref: u32,
    stopped_path: &str,
    cancel: &CancelSignal,
) -> Option<PostRun> {
    let bounded = cancel.until(request.deadline.click_by);
    let launched = host.with_existing_page(
        request.user_name,
        Purpose::Post,
        &claimed.target_id,
        &bounded,
        |page| {
            let result = resume_steps(page, request, claimed, submit_ref, stopped_path, cancel);
            Ok(keep_if_stuck(page, finished(result), cancel))
        },
    );
    match launched {
        // ページで手順を終えて、残さないタブは、ホストが閉じ終えている
        Ok(run) => run.map(|run| PostRun {
            tab_closed: run.kept.is_none(),
            ..run
        }),
        Err(e) => Some(before_page(e, &request.deadline, cancel)),
    }
}

fn resume_steps(
    page: &CdpPage,
    request: &PostRequest,
    claimed: &Claimed,
    submit_ref: u32,
    stopped_path: &str,
    cancel: &CancelSignal,
) -> Result<Value, AppError> {
    let mut stage = STAGE_PREPARE;
    let mut sent = 0usize;
    let prepared = resume_prepare(
        page,
        request,
        &Resume {
            claimed,
            submit_ref,
            stopped_path,
        },
        cancel,
        &mut stage,
        &mut sent,
    )
    .map_err(|e| {
        tag_prepare(
            request.deadline.explain(e, cancel, Instant::now()),
            stage,
            sent,
        )
    })?;
    submit(page, prepared, cancel)
}

/// 再開に渡るもの
struct Resume<'a> {
    claimed: &'a Claimed,
    submit_ref: u32,
    /// 止まった時点のパス
    stopped_path: &'a str,
}

/// 再開のページ: パスが `/home` で、止まった時点のパスと同じ（個別投稿ページの返信欄・コミュニティの投稿欄を除く）
pub(crate) fn is_resume_path(path: &str, stopped_path: &str) -> bool {
    path.eq_ignore_ascii_case("/home") && path.eq_ignore_ascii_case(stopped_path)
}

/// 再開の準備: 本人確認・ページのパス・指定された投稿ボタンを今の画面で確かめ、投稿欄が空なら本文を入れ、
/// 画像・動画を添付し、本文の一致を確かめる（`submit` は投稿ボタンと添付の枚数を選び直す）
fn resume_prepare(
    page: &CdpPage,
    request: &PostRequest,
    resume: &Resume,
    cancel: &CancelSignal,
    stage: &mut &'static str,
    sent: &mut usize,
) -> Result<PreparedPost, AppError> {
    let Resume {
        claimed,
        submit_ref,
        stopped_path,
    } = *resume;
    // 画像の添付の待ちは、時間切れの診断を返せるように利用者の取消だけを見て、期限は待ちの終わりで切る
    let user_cancel = cancel;
    let cancel = &user_cancel.until(request.deadline.click_by);
    cancel.check()?;
    page.enable(cancel)?;
    let mut observer = NetworkObserver::start(page, outcome::POST_OPERATIONS, cancel)?;
    // 最初の確認は1回で決める（待たない）。違えば、何も送らずに止まる
    let view = poll_view(page, cancel, Duration::ZERO, |view| {
        account_check::require_ready(view, request.user_name)?;
        view_is_allowed(view)?;
        if !is_resume_path(&view.page.path, stopped_path) {
            return Err(unexpected(
                "The tab is not on the X home timeline where the post stopped. Nothing was sent.",
            ));
        }
        let (position, _) = post_button(view)?;
        let stale = |_| {
            unexpected(
                "submitRef does not point at an element of this session's snapshot. Nothing was sent.",
            )
        };
        let key = interactive::key_for(&claimed.refs, submit_ref).map_err(stale)?;
        interactive::resolve(view, key).map_err(stale)?;
        if key.position() == position {
            Ok(())
        } else {
            Err(unexpected(
                "submitRef is not the post button of the composer. Nothing was sent.",
            ))
        }
    })?;
    let expected = request.post.media.len();
    let kind = request.post.kind;
    check_media_supported(&view, kind, expected)?;
    // 添付済みの投稿欄は、アップロード（動画は処理も）の完了を確かめられないので断る
    if attachment_count(&view) != 0 {
        return Err(unexpected(
            "The composer already has attached media whose upload cannot be confirmed. Nothing was sent.",
        ));
    }
    let composer = select_one(&view.candidates, &composer_query())?;
    let empty = composer
        .value
        .as_deref()
        .is_some_and(|v| v.trim().is_empty());
    if empty {
        type_text(page, &view, &request.post.text, cancel)?;
    } else {
        // 添付を送る前に、本文が同じと確かめる
        check_composer_text(&view, &request.post.text)?;
    }
    let mut staged = None;
    if expected > 0 {
        // 添付の段階。以後の失敗はタブを残さない。X へ送れた数は `sent` に入る（1件でも送ったら記録する）
        *stage = kind.stage();
        staged = Some(attach_media(
            page,
            &mut observer,
            request,
            user_cancel,
            sent,
        )?);
    }
    let escaped = close_typeahead(page, cancel)?;
    poll_before_click(page, cancel, escaped, |view| {
        account_check::require_ready(view, request.user_name)?;
        view_is_allowed(view)?;
        if !is_resume_path(&view.page.path, stopped_path) {
            return Err(unexpected(
                "The tab left the X home timeline. Nothing was sent.",
            ));
        }
        check_composer_text(view, &request.post.text)?;
        check_attachments(view, kind, expected)?;
        select_post_button(view).map(|_| ())
    })?;
    cancel.check()?;
    Ok(PreparedPost {
        user_name: request.user_name.to_string(),
        weighted: request.post.weighted,
        uploads: expected,
        kind,
        text: request.post.text.clone(),
        observer,
        rejection: request.rejection.cloned(),
        deadline: request.deadline,
        _staged: staged,
    })
}

/// 画面が許可された場所（`x.com` の禁止でないパス）か
fn view_is_allowed(view: &PageView) -> Result<(), AppError> {
    crate::browser::select::check_location(&view.page.host, &view.page.path)
        .map_err(|_| unexpected("The tab is not on an allowed X page. Nothing was sent."))
}

/// 冷却ガードへ記録するか（クリックした・添付を送った後の失敗と、成功）。準備段階の失敗は記録しない。
/// 添付を送った後でクリック前に止まっただけなら、履歴だけ残して冷却は付けない（Xの制限の拒否だけが冷却になる）
pub fn should_record(result: &Result<Value, AppError>) -> bool {
    match result {
        Ok(_) => true,
        Err(e) => {
            e.details["postAttempted"] == true
                || (e.details["stage"].as_str().is_some_and(is_upload_stage)
                    && e.details["uploadAttempts"].as_u64().unwrap_or(0) > 0)
        }
    }
}

/// 準備（クリック前）。失敗は `postAttempted: false`（stage は `browser_prepare` か `image_upload`・`video_upload`）
pub fn prepare(
    page: &CdpPage,
    request: &PostRequest,
    cancel: &CancelSignal,
) -> Result<PreparedPost, AppError> {
    let mut stage = STAGE_PREPARE;
    // X へ実際に送れた添付の数（ローカルの失敗は 0 のまま）
    let mut sent = 0usize;
    prepare_steps(page, request, cancel, &mut stage, &mut sent).map_err(|e| {
        tag_prepare(
            request.deadline.explain(e, cancel, Instant::now()),
            stage,
            sent,
        )
    })
}

fn prepare_steps(
    page: &CdpPage,
    request: &PostRequest,
    cancel: &CancelSignal,
    stage: &mut &'static str,
    sent: &mut usize,
) -> Result<PreparedPost, AppError> {
    let user_cancel = cancel;
    let cancel = &user_cancel.until(request.deadline.click_by);
    cancel.check()?;
    page.enable(cancel)?;
    let mut observer = NetworkObserver::start(page, outcome::POST_OPERATIONS, cancel)?;
    page.navigate(&urls::home_url(), cancel)?;
    account_check::ensure_signed_in(page, request.user_name, SETTLE_WAIT, cancel)?;

    let view = wait_for_composer(page, cancel)?;
    reject_overlay(&view)?;
    check_media_supported(&view, request.post.kind, request.post.media.len())?;
    type_text(page, &view, &request.post.text, cancel)?;

    let mut staged = None;
    if !request.post.media.is_empty() {
        // 添付の段階。以後の失敗はタブを残さない。X へ送れた数は `sent` に入る（1件でも送ったら記録する）
        *stage = request.post.kind.stage();
        staged = Some(attach_media(
            page,
            &mut observer,
            request,
            user_cancel,
            sent,
        )?);
    }

    // クリック前の最終確認: 覆い・投稿欄の文字・添付の枚数・投稿ボタン
    let escaped = close_typeahead(page, cancel)?;
    poll_before_click(page, cancel, escaped, |view| {
        // 入力・添付の間にアカウントが切り替わっていないか、画面で照合し直す
        account_check::require_ready(view, request.user_name)?;
        check_composer_text(view, &request.post.text)?;
        check_attachments(view, request.post.kind, request.post.media.len())?;
        select_post_button(view).map(|_| ())
    })?;
    cancel.check()?;
    Ok(PreparedPost {
        user_name: request.user_name.to_string(),
        weighted: request.post.weighted,
        uploads: request.post.media.len(),
        kind: request.post.kind,
        text: request.post.text.clone(),
        observer,
        rejection: request.rejection.cloned(),
        deadline: request.deadline,
        _staged: staged,
    })
}

/// 送信。投稿ボタンを選び直して、クリックを1回だけ送り、`CreateTweet` の応答で判定する。
/// `mousePressed` の直前（`postAttempted` が真になる点）より後の失敗は、すべて `POST_UNCERTAIN`
pub fn submit(
    page: &CdpPage,
    mut prepared: PreparedPost,
    cancel: &CancelSignal,
) -> Result<Value, AppError> {
    let uploads = prepared.uploads;
    let kind = prepared.kind;
    // 添付を送った後の失敗は、添付の段階として記録する（`should_record`）
    let stage = if uploads > 0 {
        kind.stage()
    } else {
        STAGE_PREPARE
    };
    let deadline = prepared.deadline;
    let user_cancel = cancel;
    let before_click = |e: AppError| {
        tag_prepare(
            deadline.explain(e, user_cancel, Instant::now()),
            stage,
            uploads,
        )
    };
    let point = (|| -> Result<Point, AppError> {
        let cancel = &user_cancel.until(deadline.click_by);
        cancel.check()?;
        // 入力や添付の直後に押さない。少し待ってから画面を確かめる
        human::pause(cancel, 500, 1500)?;
        // 候補が開いたままなら、Escape を1回だけ送る（ループにしない）
        let escaped = close_typeahead(page, cancel)?;
        // クリックの直前に、どの経路でも本文が同じで、添付の枚数が画像の数と等しいことを確かめる
        let check = |view: &PageView| {
            account_check::require_ready(view, &prepared.user_name)?;
            check_composer_text(view, &prepared.text)?;
            check_attachments(view, kind, uploads)?;
            select_post_button(view).map(|_| ())
        };
        let view = poll_before_click(page, cancel, escaped, check)?;
        let point = select_post_button(&view)?;
        let (_, button) = post_button(&view)?;
        page.prepare_for_input(cancel)?;
        // 投稿ボタンまでマウスを複数段で動かし、少し置く。押す点は、中心で押せると確かめた点のまま
        human::move_to(page, point, cancel)?;
        human::pause(cancel, 150, 450)?;
        // 移動と待ちの間に画面がずれていたら押さない（移動もクリックも繰り返さない）
        let moved = || {
            moved_before_click(
                page,
                "The post button moved or was covered just before the click. Nothing was sent.",
                cancel,
            )
        };
        let now = script::probe_hit_target(page, point, cancel)?;
        if check_same_hit(button, now.as_ref()).is_err() {
            // 移動の間に候補が開いたときだけ、Escape を1回送り、確かめ直して当たり判定を1回だけ取り直す
            if !collect(page, cancel).is_ok_and(|view| typeahead_open(&view)) {
                return Err(moved());
            }
            press_escape(page, cancel)?;
            let view = poll_view_scrolled(page, cancel, SETTLE_BEFORE_CLICK, check)?;
            let (_, button) = post_button(&view)?;
            let now = script::probe_hit_target(page, point, cancel)?;
            if check_same_hit(button, now.as_ref()).is_err() {
                return Err(moved());
            }
        }
        cancel.check()?;
        Ok(point)
    })()
    .map_err(before_click)?;

    // ここから先は投稿が送られた可能性がある（印を立てた後は、何が起きても成否不明として扱う）
    let clicked_at = Instant::now();
    if press_and_release(page, point).is_err() {
        return Err(outcome::uncertain(prepared.uploads));
    }
    finish_after_click(page, &mut prepared, clicked_at, cancel)
}

/// 押す直前に当たり判定がずれたときの失敗。人間チェックへ移されたのなら、その失敗にする
fn moved_before_click(page: &CdpPage, message: &str, cancel: &CancelSignal) -> AppError {
    script::collect(page, &ScriptOptions::default(), cancel)
        .ok()
        .and_then(|view| account_check::reject_human_check(&view).err())
        .unwrap_or_else(|| unexpected(message))
}

/// `postAttempted` の印を立てて、押して離す（取消では途中で止めない）
fn press_and_release(page: &CdpPage, point: Point) -> Result<(), BrowserError> {
    let never = CancelSignal::never();
    for (kind, buttons) in [("mousePressed", 1), ("mouseReleased", 0)] {
        page.send(
            "Input.dispatchMouseEvent",
            Some(json!({
                "type": kind,
                "x": point.x,
                "y": point.y,
                "button": "left",
                "buttons": buttons,
                "clickCount": 1,
            })),
            DEFAULT_TIMEOUT,
            &never,
        )?;
    }
    Ok(())
}

/// クリックの後。応答を待ち、判定する。タブは操作しない（読み取りのスクリプトだけ）
fn finish_after_click(
    page: &CdpPage,
    prepared: &mut PreparedPost,
    clicked_at: Instant,
    cancel: &CancelSignal,
) -> Result<Value, AppError> {
    let waited = prepared.observer.wait_for(
        page,
        outcome::POST_OPERATIONS,
        clicked_at,
        response_wait(),
        cancel,
    );
    let observation = match waited {
        Ok(observation) => observation,
        Err(_) => return Err(outcome::uncertain(prepared.uploads)),
    };
    let requested = outcome::POST_OPERATIONS
        .iter()
        .any(|operation| prepared.observer.has_requested(operation));
    // 本文が読めない 2xx のときだけ、トーストの ID で予備確認する
    let toast = observation
        .as_ref()
        .filter(|o| {
            !o.failed && o.body.is_none() && o.status.is_some_and(|s| (200..300).contains(&s))
        })
        .and_then(|_| {
            let wait = prepared.deadline.toast_wait(Instant::now());
            find_toast_id(page, &prepared.user_name, wait, cancel)
        });
    let verdict = outcome::judge(
        requested,
        observation.as_ref(),
        toast.as_deref(),
        &prepared.user_name,
    );
    // 記録が有効なときだけ、X の拒否の文面を伏字にして集める（結果の欄には入れない）
    if let (Some(sink), outcome::Verdict::Rejected { http_status, body }) =
        (&prepared.rejection, &verdict)
    {
        sink.record("post_creation", *http_status, body.as_ref());
    }
    // 判定は pure。成功でも失敗でも、固定の欄だけで返す
    outcome::into_result(verdict, prepared.weighted, prepared.uploads)
}

/// 自分の `/status/<数字>` へのリンクを持つトースト（アラート。投稿一覧の外）の ID
fn find_toast_id(
    page: &CdpPage,
    user_name: &str,
    wait: Duration,
    cancel: &CancelSignal,
) -> Option<String> {
    let deadline = Instant::now() + wait;
    loop {
        if let Ok(view) = collect(page, cancel)
            && let Some(id) = toast_status_id(&view, user_name)
        {
            return Some(id);
        }
        if Instant::now() >= deadline || cancel.sleep(POLL).is_err() {
            return None;
        }
    }
}

/// 画面のトースト（アラート。投稿一覧の外）にある、自分の `/status/<数字>` へのリンクの ID
fn toast_status_id(view: &PageView, user_name: &str) -> Option<String> {
    view.candidates
        .iter()
        .filter(|c| c.in_alert && !c.in_article)
        .filter_map(|c| c.href_path.as_deref())
        .find_map(|path| outcome::status_id_from_path(path, user_name))
}

// ---- 準備の部品 ----

/// 画面の候補を集める。上限で打ち切られたら（覆いやトーストを見落とすので）止める
fn collect(page: &CdpPage, cancel: &CancelSignal) -> Result<PageView, AppError> {
    collect_with(page, cancel, false)
}

/// `collect` に、集める前の投稿ボタンのスクロールを選べるようにしたもの。投稿ボタンが押せるかを確かめる
/// 前（添付の完了の判定・クリック前の確認）は `true` にする。長い本文と画像のプレビューで投稿欄が縦に伸びると、
/// ボタンが窓（窓の高さ`innerHeight`）の外へ出て候補から消えるため。スクロールは投稿ボタンを押す操作ではない
fn collect_with(
    page: &CdpPage,
    cancel: &CancelSignal,
    scroll_post_button: bool,
) -> Result<PageView, AppError> {
    let options = ScriptOptions {
        limit: CANDIDATE_LIMIT,
        value_max: VALUE_MAX,
        scroll_post_button,
        ..ScriptOptions::default()
    };
    let view = script::collect(page, &options, cancel)?;
    if view.truncated {
        return Err(unexpected(
            "The X screen has too many elements to check safely. Nothing was sent.",
        ));
    }
    Ok(view)
}

/// 画面を集め直しながら、`check` を満たすまで `wait` まで待つ（描画の遅れに備える）。
/// 覆い（ダイアログ・シート）は待たずに止める。時間内に満たせなければ最後の失敗を返す
fn poll_view(
    page: &CdpPage,
    cancel: &CancelSignal,
    wait: Duration,
    check: impl Fn(&PageView) -> Result<(), AppError>,
) -> Result<PageView, AppError> {
    poll_view_with(page, cancel, wait, false, check)
}

/// `poll_view` で、集めるたびに投稿ボタンを窓の中へスクロールする（クリック前の確認用。`collect_with` 参照）
fn poll_view_scrolled(
    page: &CdpPage,
    cancel: &CancelSignal,
    wait: Duration,
    check: impl Fn(&PageView) -> Result<(), AppError>,
) -> Result<PageView, AppError> {
    poll_view_with(page, cancel, wait, true, check)
}

fn poll_view_with(
    page: &CdpPage,
    cancel: &CancelSignal,
    wait: Duration,
    scroll_post_button: bool,
    check: impl Fn(&PageView) -> Result<(), AppError>,
) -> Result<PageView, AppError> {
    let deadline = Instant::now() + wait;
    loop {
        let view = collect_with(page, cancel, scroll_post_button)?;
        reject_overlay(&view)?;
        match check(&view) {
            Ok(()) => return Ok(view),
            // 人間チェックは待っても消えないので、待たずに返す
            Err(e) if e.code == "HUMAN_CHECK_REQUIRED" || Instant::now() >= deadline => {
                return Err(e);
            }
            Err(_) => cancel.sleep(POLL)?,
        }
    }
}

fn unexpected(message: &str) -> AppError {
    AppError::new("BROWSER_UNEXPECTED_SCREEN", message)
}

/// ダイアログ・シート（ブーストの `sheetDialog` など）が出ていたら止める
fn reject_overlay(view: &PageView) -> Result<(), AppError> {
    let covered = view
        .candidates
        .iter()
        .any(|c| c.in_dialog || c.in_sheet || c.testid == "sheetDialog");
    if covered {
        Err(unexpected(
            "An unexpected dialog or sheet is covering the X screen. Nothing was sent.",
        ))
    } else {
        Ok(())
    }
}

/// testid の無い画面の投稿欄（`textarea`）か。従来の画面の欄は `contenteditable` の `div`
fn is_plain_text_area(composer: &Candidate) -> bool {
    composer.tag == "textarea"
}

/// 添付つきの投稿を、対応していない画面（添付後の構造が未確認の `textarea` の欄）では入力の前に止める
fn check_media_supported(view: &PageView, kind: MediaKind, count: usize) -> Result<(), AppError> {
    let composer = select_one(&view.candidates, &composer_query())?;
    if count > 0 && is_plain_text_area(composer) {
        let noun = kind.noun();
        let mut error = unexpected(&format!(
            "Attaching {noun}s is not supported on the version of the X screen shown to this account. Nothing was sent. Do not retry with {noun}s.",
        ));
        error.details = json!({ "attachmentsSupported": false });
        return Err(error);
    }
    Ok(())
}

fn composer_query() -> Query {
    Query::new().testid(COMPOSER_TESTID)
}

/// 投稿欄が現れるまで待つ（覆いが出たらその時点で止める）
fn wait_for_composer(page: &CdpPage, cancel: &CancelSignal) -> Result<PageView, AppError> {
    let deadline = Instant::now() + COMPOSER_WAIT;
    let mut settled = false;
    loop {
        let view = collect(page, cancel)?;
        // 本人確認の後で人間チェックへ移されたら、投稿欄を待たない
        if urls::page_area(&view.page.host, &view.page.path) == "humanCheck" {
            return Err(account_check::human_check_required());
        }
        reject_overlay(&view)?;
        if !find(&view.candidates, &composer_query()).is_empty() {
            if settled {
                return Ok(view);
            }
            // 読み込みの直後に操作しない。少し待ってから画面を取り直す（待つ間に配置が変わっても、取り直した画面で操作する）
            settled = true;
            human::pause(cancel, 800, 2000)?;
            continue;
        }
        if Instant::now() >= deadline {
            return Err(unexpected(
                "The post composer did not appear on the X home screen. Nothing was sent.",
            ));
        }
        cancel.sleep(POLL)?;
    }
}

/// 投稿欄をクリックしてフォーカスし、本文を入力する。入力欄が空でなければ止める（下書きと混ぜない）
fn type_text(
    page: &CdpPage,
    view: &PageView,
    text: &str,
    cancel: &CancelSignal,
) -> Result<(), AppError> {
    let composer = select_one(&view.candidates, &composer_query())?;
    if composer
        .value
        .as_deref()
        .is_none_or(|v| !v.trim().is_empty())
    {
        return Err(unexpected(
            "The post composer is not empty. Nothing was sent.",
        ));
    }
    // 押せることは中心点で確かめる。実際に押すのは、欄の中のランダムな点（人の操作に近づける）
    let center = clickable_point(composer)?;
    let mut point = human::random_point(&composer.rect, center, view.page.width, view.page.height);
    human::pause(cancel, 300, 900)?;
    page.prepare_for_input(cancel)?;
    // 選んだ点に投稿欄が当たらなければ、確かめ済みの中心を押す
    // 欄の子要素に当たった点は、page_script.js の `hitTargetAt` が欄そのものの情報へ寄せるので一致する
    let on_composer = |point: Point| -> Result<bool, AppError> {
        let hit = script::probe_hit_target(page, point, cancel)?;
        Ok(check_same_hit(composer, hit.as_ref()).is_ok())
    };
    let moved = || {
        moved_before_click(
            page,
            "The post composer moved or was covered just before the click. Nothing was sent.",
            cancel,
        )
    };
    if !on_composer(point)? {
        point = center;
        if !on_composer(point)? {
            return Err(moved());
        }
    }
    // マウスを運んで少し置き、押す直前にもう一度確かめる（移動もクリックも繰り返さない）
    human::move_to(page, point, cancel)?;
    human::pause(cancel, 60, 180)?;
    if !on_composer(point)? {
        return Err(moved());
    }
    page.click_at(point.x, point.y, cancel)?;
    // クリック直後は画面が一瞬乱れることがある。投稿欄が1つあり focused になるまで待つ（覆いは待たずに止める）
    poll_view(page, cancel, SETTLE_BEFORE_CLICK, |view| {
        composer_step_check(view, COMPOSER_STEP_AFTER_CLICK, |composer| {
            if composer.focused {
                Ok(())
            } else {
                Err(unexpected(
                    "The post composer could not be focused. Nothing was sent.",
                ))
            }
        })
    })?;
    human::pause(cancel, 300, 800)?;
    // 1 文字ずつに近い入力（文字ごとにランダムな間隔。合計の上限あり）。本文の照合は入力の後に必ず行う
    // 候補が開いたままの Enter は、改行ではなく候補の選択になって本文が変わるので、改行の前に閉じる
    let mut wait_left = human::scaled(SUGGESTION_WAIT_TOTAL);
    human::type_text(
        page,
        text,
        !is_plain_text_area(composer),
        cancel,
        &mut |typed| close_suggestions_before_enter(page, typed, &mut wait_left, cancel),
    )?;
    human::pause(cancel, 250, 700)?;
    // 候補は入力より遅れて開くので、開きうる本文のときは、改行の前と同じ短い間待つ
    if may_open_suggestions(text) {
        wait_for_suggestions(page, human::scaled(SUGGESTION_WAIT), cancel)?;
    }
    // 本文が #… や @… で終わると、候補（typeahead）と、外側クリック用の透明な全画面の要素が開き、投稿ボタンを覆う。
    // Escape を1回送って閉じる（/home のインライン欄では、本文も作成欄も変わらないことを本物の X で観測した）。
    // その後の本文の照合が、本文が変わっていないことを確かめる
    press_escape(page, cancel)?;
    poll_view(page, cancel, SETTLE_BEFORE_CLICK, |view| {
        composer_step_check(view, COMPOSER_STEP_AFTER_TYPING, |composer| {
            if composer_matches(composer, text) {
                Ok(())
            } else {
                Err(composer_mismatch(composer, text))
            }
        })
    })
    .map(|_| ())
}

/// 投稿欄の入力の段階の固定語（エラーの `composerStep`）
const COMPOSER_STEP_AFTER_CLICK: &str = "afterClick";
const COMPOSER_STEP_AFTER_TYPING: &str = "afterTyping";

/// 投稿欄を1つに絞って `check` に渡す。失敗には、段階の固定語（`composerStep`）と、画面の区分（`pageArea`。生のパスは出さない）を足す。
/// 投稿欄が消えていたら、その段階に合わせた固有の文面にする
fn composer_step_check(
    view: &PageView,
    step: &'static str,
    check: impl FnOnce(&Candidate) -> Result<(), AppError>,
) -> Result<(), AppError> {
    let result = match select_one(&view.candidates, &composer_query()) {
        Ok(composer) => check(composer),
        Err(SelectError::NotFound) => Err(unexpected(if step == COMPOSER_STEP_AFTER_CLICK {
            "The post composer disappeared after it was clicked. Nothing was sent."
        } else {
            "The post composer disappeared after the text was typed. Nothing was sent."
        })),
        Err(e) => Err(e.into()),
    };
    let area = urls::page_area(&view.page.host, &view.page.path);
    result.map_err(|error| {
        // X が人間チェックの画面へ移したときは、汎用の想定外の画面ではなく固有の失敗にする（タブは残さない）
        let mut error = if area == "humanCheck" {
            account_check::human_check_required()
        } else {
            error
        };
        if !error.details.is_object() {
            error.details = json!({});
        }
        error.details["composerStep"] = json!(step);
        error.details["pageArea"] = json!(area);
        error
    })
}

/// 照合用に正規化する（NFC・改行コード・前後の空白）
fn normalize_text(text: &str) -> String {
    text.nfc()
        .collect::<String>()
        .replace("\r\n", "\n")
        .replace('\r', "\n")
        .replace('\u{00A0}', " ")
        .trim()
        .to_string()
}

/// 投稿欄の値が、入力した本文と（正規化して）一致するか。切り詰められていても不一致
pub fn composer_matches(candidate: &Candidate, text: &str) -> bool {
    let Some(value) = candidate.value.as_deref() else {
        return false;
    };
    candidate.value_length == value.chars().count() && normalize_text(value) == normalize_text(text)
}

/// 診断に載せる文字数の上限
const MISMATCH_PREVIEW_CHARS: usize = 400;

/// 改行・復帰・nbsp を見える形にし、上限で切る
fn visualize(text: &str) -> String {
    let shown: String = text
        .chars()
        .take(MISMATCH_PREVIEW_CHARS)
        .map(|c| match c {
            '\n' => "\\n".to_string(),
            '\r' => "\\r".to_string(),
            '\u{00A0}' => "\\u00a0".to_string(),
            c => c.to_string(),
        })
        .collect();
    if text.chars().count() > MISMATCH_PREVIEW_CHARS {
        format!("{shown}…")
    } else {
        shown
    }
}

/// 本文の不一致の失敗。実際の値と期待値（可視化・上限あり）を `details` に足す
fn composer_mismatch(candidate: &Candidate, text: &str) -> AppError {
    let mut error =
        unexpected("The text in the post composer did not match what was typed. Nothing was sent.");
    error.details = json!({
        "composerValue": candidate.value.as_deref().map(visualize),
        "composerValueLength": candidate.value_length,
        "expectedText": visualize(text),
        "expectedLength": text.chars().count(),
    });
    error
}

fn check_composer_text(view: &PageView, text: &str) -> Result<(), AppError> {
    let composer = select_one(&view.candidates, &composer_query())?;
    if composer_matches(composer, text) {
        Ok(())
    } else {
        Err(composer_mismatch(composer, text))
    }
}

/// 投稿ボタンを1つに絞り、押せる状態（見えている・有効・覆われていない）を確かめて、クリックする点を返す
/// 押せないときの失敗には、理由の固定語（`postButton`）と、候補（typeahead）が開いていたか（`typeaheadOpen`）を足す
fn select_post_button(view: &PageView) -> Result<Point, AppError> {
    let picked =
        post_button(view).and_then(|(_, button)| clickable_point(button).map_err(AppError::from));
    picked.map_err(|mut error| {
        if !error.details.is_object() {
            error.details = json!({});
        }
        error.details["postButton"] = json!(post_button_state(view));
        error.details["typeaheadOpen"] = json!(typeahead_open(view));
        error
    })
}

/// ハッシュタグ・メンションの候補（typeahead の `listbox`・`typeaheadResult`）が開いているか。
/// 候補が開くと、外側クリック用の透明な全画面の要素（testid・role 無し）が投稿ボタンを覆う
fn typeahead_open(view: &PageView) -> bool {
    view.candidates
        .iter()
        .any(|c| c.testid.starts_with("typeahead") || c.role == "listbox")
}

/// Escape を1回送る（候補を閉じる。再試行はしない）。投稿ボタンは押さない
fn press_escape(page: &CdpPage, cancel: &CancelSignal) -> Result<(), AppError> {
    page.press_key("Escape", 27, cancel)?;
    Ok(())
}

/// 最後の語が `#…`・`@…`・`$…` で、候補（typeahead）が開きうるか
fn may_open_suggestions(typed: &str) -> bool {
    typed
        .rsplit(char::is_whitespace)
        .next()
        .is_some_and(|word| word.contains(['#', '＃', '@', '＠', '$']))
}

/// 改行の Enter の前に、直前の語の候補が開いていれば Escape を1回送って閉じる。候補は入力より遅れて開くので、
/// 開きうる語の後だけ短い間待つ（`wait_left` は本文全体で待てる残りの時間）
fn close_suggestions_before_enter(
    page: &CdpPage,
    typed: &str,
    wait_left: &mut Duration,
    cancel: &CancelSignal,
) -> Result<(), BrowserError> {
    if !may_open_suggestions(typed) {
        return Ok(());
    }
    let started = Instant::now();
    let limit = human::scaled(SUGGESTION_WAIT).min(*wait_left);
    let open = wait_for_suggestions(page, limit, cancel)?;
    *wait_left = wait_left.saturating_sub(started.elapsed());
    if open {
        page.press_key("Escape", 27, cancel)?;
        human::pause(cancel, 60, 160)?;
    }
    Ok(())
}

/// 候補（typeahead）が開くまで、`limit` まで待つ（開けば `true`）
fn wait_for_suggestions(
    page: &CdpPage,
    limit: Duration,
    cancel: &CancelSignal,
) -> Result<bool, BrowserError> {
    let options = ScriptOptions {
        limit: CANDIDATE_LIMIT,
        value_max: VALUE_MAX,
        ..ScriptOptions::default()
    };
    let started = Instant::now();
    loop {
        if typeahead_open(&script::collect(page, &options, cancel)?) {
            return Ok(true);
        }
        if started.elapsed() >= limit {
            return Ok(false);
        }
        cancel.sleep(SUGGESTION_POLL)?;
    }
}

/// クリック前の確認の直前に、候補が開いたままなら Escape を1回だけ送る（開いていなければ何もしない）。
/// 送ったら `true`
fn close_typeahead(page: &CdpPage, cancel: &CancelSignal) -> Result<bool, AppError> {
    let open = typeahead_open(&collect(page, cancel)?);
    if open {
        press_escape(page, cancel)?;
    }
    Ok(open)
}

/// 投稿ボタンが、開いた候補に覆われているか
fn covered_by_suggestions(view: &PageView) -> bool {
    post_button_state(view) == "covered" && typeahead_open(view)
}

/// クリック前の確認の周回（投稿ボタンを窓の中へ寄せる）。候補が遅れて開いてボタンを覆ったら、この段階で
/// 1回だけ Escape を送る（`escaped` が真なら、直前の `close_typeahead` で送り済み）。`check` は本文も照合すること
fn poll_before_click(
    page: &CdpPage,
    cancel: &CancelSignal,
    escaped: bool,
    check: impl Fn(&PageView) -> Result<(), AppError>,
) -> Result<PageView, AppError> {
    let escaped = Cell::new(escaped);
    poll_view_scrolled(page, cancel, SETTLE_BEFORE_CLICK, |view| {
        let result = check(view);
        if result.is_err() && !escaped.get() && covered_by_suggestions(view) {
            escaped.set(true);
            press_escape(page, cancel)?;
        }
        result
    })
}

/// 投稿欄の中の投稿ボタン（1つだけ）の、候補の位置と候補
///
/// 窓の外・非表示のボタンは候補に出ないので、`post_buttons`（ページ全体での数。クリック前の確認では必ず取る）が
/// 2つ以上なら、候補が1つでも止める（本物が隠れていて、別のボタンだけが残った画面で押さない）
fn post_button(view: &PageView) -> Result<(usize, &Candidate), AppError> {
    if view.post_buttons.len() > 1 {
        return Err(unexpected(
            "More than one post button was found. Nothing was sent.",
        ));
    }
    let buttons: Vec<(usize, &Candidate)> = view
        .candidates
        .iter()
        .enumerate()
        .filter(|(_, c)| c.in_composer && POST_BUTTON_TESTIDS.contains(&c.testid.as_str()))
        .collect();
    match buttons.as_slice() {
        [button] => Ok(*button),
        [] => Err(unexpected(
            "The post button was not found. Nothing was sent.",
        )),
        _ => Err(unexpected(
            "More than one post button was found. Nothing was sent.",
        )),
    }
}

/// 投稿ボタンが押せない理由を固定の語で返す（時間切れの診断用。`ready` は押せる）。
/// `none`: 投稿欄に投稿ボタンが無い / `multiple`: 2つ以上ある / `notVisible`: ある（または窓の外）が見えていない /
/// `disabled`: 無効 / `covered`: 中心が別の要素に覆われている / `ready`: 押せる
fn post_button_state(view: &PageView) -> &'static str {
    let in_window: Vec<&Candidate> = view
        .candidates
        .iter()
        .filter(|c| c.in_composer && POST_BUTTON_TESTIDS.contains(&c.testid.as_str()))
        .collect();
    match in_window.as_slice() {
        [] => match view.post_buttons.len() {
            0 => "none",
            1 => "notVisible",
            _ => "multiple",
        },
        [button] => match clickable_point(button) {
            Ok(_) => "ready",
            Err(SelectError::NotVisible) => "notVisible",
            Err(SelectError::Disabled) => "disabled",
            Err(_) => "covered",
        },
        _ => "multiple",
    }
}

/// 投稿ボタンを覆っている要素の識別（testid があれば testid、無ければ「tag role」）。覆われていなければ `None`。
/// ページが付けた短い識別子だけで、本文・URL・テキストは入れない（長さも切る）
fn post_button_covered_by(view: &PageView) -> Option<String> {
    let mut buttons = view
        .candidates
        .iter()
        .filter(|c| c.in_composer && POST_BUTTON_TESTIDS.contains(&c.testid.as_str()));
    let (button, None) = (buttons.next()?, buttons.next()) else {
        return None;
    };
    if post_button_state(view) != "covered" {
        return None;
    }
    let by = button.covered_by.as_ref()?;
    let name = if by.testid.is_empty() {
        format!("{} {}", by.tag, by.role).trim().to_string()
    } else {
        by.testid.clone()
    };
    Some(name.chars().take(64).collect())
}

/// 投稿欄の中の添付の数。添付の入れ物（`data-testid="attachments"`。`page_script.js` の `inAttachments`）の
/// 中の画像 1 枚ごとに `role="group"` の枠が 1 つある（取り消しボタンには testid が無く、名前は表示言語で
/// 変わるので使わない）。入れ物自身は role が無く、枠にならない。投稿欄の外（タイムラインの投稿など）は数えない。
/// testid の無い画面では、ページ内スクリプトがプレビュー自身（`img`・`video`）に `attachments` を付けるので、それを数える
fn attachment_count(view: &PageView) -> usize {
    view.candidates
        .iter()
        .filter(|c| {
            c.in_composer
                && c.in_attachments
                && (c.role == "group"
                    || (c.testid == "attachments" && matches!(c.tag.as_str(), "img" | "video")))
        })
        .count()
}

/// 添付の数が、投稿する画像・動画の数と等しいか（クリックの前に必ず確かめる）
fn check_attachments(view: &PageView, kind: MediaKind, expected: usize) -> Result<(), AppError> {
    if attachment_count(view) == expected {
        Ok(())
    } else {
        Err(unexpected(&format!(
            "The number of attached {}s does not match the post. Nothing was sent.",
            kind.noun()
        )))
    }
}

// ---- 添付（画像・動画） ----

/// 検証済みの添付を一時フォルダーへ写し、投稿欄の入力へ選ばせ、完了を確かめる
fn attach_media(
    page: &CdpPage,
    observer: &mut NetworkObserver,
    request: &PostRequest,
    cancel: &CancelSignal,
    sent: &mut usize,
) -> Result<StagedFiles, AppError> {
    let kind = request.post.kind;
    // ここまでの失敗はローカルの失敗（X へは何も送っていない）。`sent` は 0 のまま
    let (staged, files) = stage_files(request.staging_root, kind, &request.post.media)?;
    // ホーム表示以降に溜まった無関係なイベントを先に読み出す（後の upload の要求がその後ろに埋もれないように）
    observer.pump_queued(page, QUEUE_BUDGET, cancel)?;
    page.set_file_input_files(FILE_INPUT_EXPRESSION, &files, cancel)?;
    let expected = request.post.media.len();
    let mut seen = 0usize;
    let waited = wait_for_uploads(
        page,
        observer,
        (kind, expected),
        request.rejection,
        request.deadline,
        cancel,
        &mut seen,
    );
    // 実際に upload.x.com へ送れた数だけを数える。1件は INIT・APPEND・FINALIZE の要求になるので、
    // 終わった INIT と、通信中の INIT の数を添付の数とする
    *sent = match waited {
        Ok(()) => expected,
        Err(_) => {
            let running = observer
                .in_flight()
                .iter()
                .filter(|operation| **operation == UPLOAD_INIT)
                .count();
            (seen + running).min(expected)
        }
    };
    waited?;
    Ok(staged)
}

fn media_failed(kind: MediaKind, message: &str) -> AppError {
    AppError::new(kind.failure_code(), message)
}

/// 添付を状態ルート内の一時フォルダーへ写す（フォルダーは手放すと消える）
fn stage_files(
    root: &Path,
    kind: MediaKind,
    media: &[Attachment],
) -> Result<(StagedFiles, Vec<PathBuf>), AppError> {
    let noun = kind.noun();
    let io = |_| {
        media_failed(
            kind,
            &format!("The {noun} could not be prepared for upload. The post was not sent."),
        )
    };
    std::fs::create_dir_all(root).map_err(io)?;
    let dir = root.join(format!("upload-{}", hex::encode(rand::random::<[u8; 8]>())));
    std::fs::create_dir(&dir).map_err(io)?;
    // 作った直後から片付け対象にする（途中で失敗しても残さない）
    let staged = StagedFiles { dir: dir.clone() };
    private_directory(&dir)?;
    let mut files = Vec::new();
    for (index, attachment) in media.iter().enumerate() {
        let extension = attachment.name.rsplit('.').next().unwrap_or("bin");
        let path = dir.join(format!("{noun}-{index}.{extension}"));
        let mut file = new_private_file(&path)?;
        std::io::Write::write_all(&mut file, &attachment.bytes).map_err(io)?;
        files.push(path);
    }
    Ok((staged, files))
}

/// X の動画処理の状態（FINALIZE と STATUS の応答の `processing_info.state`）
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Processing {
    /// まだ終わっていない（本文が読めない場合を含む）
    Pending,
    Succeeded,
    Failed,
}

/// 応答の本文から処理の状態を読む。`processing_info` が無い FINALIZE は処理が要らないので成功。
/// 本文は判定だけに使い、応答・記録・診断へは出さない
fn processing_state(operation: &str, body: Option<&Value>) -> Processing {
    let Some(body) = body.filter(|body| body.is_object()) else {
        return Processing::Pending;
    };
    let info = &body["processing_info"];
    if info.is_null() && operation == UPLOAD_FINALIZE {
        return Processing::Succeeded;
    }
    match info["state"].as_str() {
        Some("succeeded") => Processing::Succeeded,
        Some("failed") => Processing::Failed,
        _ => Processing::Pending,
    }
}

/// 添付の数と upload.x.com の応答で、アップロード（動画は X の処理まで）の完了を確かめる。失敗しても再試行しない
fn wait_for_uploads(
    page: &CdpPage,
    observer: &mut NetworkObserver,
    (kind, expected): (MediaKind, usize),
    rejection: Option<&RejectionSink>,
    post_deadline: PostDeadline,
    cancel: &CancelSignal,
    seen: &mut usize,
) -> Result<(), AppError> {
    let deadline = post_deadline.before_click(Instant::now(), upload_wait());
    // 成功で終わった FINALIZE の数（画像 1 枚につき 1 つ）
    let mut finalized = 0usize;
    // 動画は X の処理が終わるまで完了にしない（画像は待たない）
    let mut processing = match kind {
        MediaKind::Image => Processing::Succeeded,
        MediaKind::Video => Processing::Pending,
    };
    let grace = upload_grace();
    // upload の要求が 1 件も無いまま、添付の枠だけが出て投稿ボタンが押せる状態になった時刻
    let mut unobserved_since: Option<Instant> = None;
    // 候補が遅れて開いたときの Escape は、この待ちで1回だけ（本文は、後のクリック前の確認で照合する）
    let mut escaped = false;
    loop {
        observer.pump(page, POLL, cancel)?;
        // pump は 1 周 1 件なので、溜まりを空にしてから判定する（空にできたかも早期失敗の条件）
        let drained = observer.pump_queued(page, QUEUE_BUDGET, cancel)?;
        for obs in observer.take_done() {
            if obs.kind == RequestKind::Upload && obs.operation == UPLOAD_INIT {
                *seen += 1;
            }
            match upload_state(&obs) {
                UploadState::Failed => {
                    if !obs.failed
                        && let (Some(sink), Some(status)) = (rejection, obs.status)
                    {
                        sink.record(kind.stage(), status, obs.body.as_ref());
                    }
                    return Err(upload_failure(kind, &obs));
                }
                UploadState::Ok => {
                    let finalize = obs.operation == UPLOAD_FINALIZE;
                    if finalize {
                        finalized += 1;
                    }
                    if kind == MediaKind::Video && (finalize || obs.operation == UPLOAD_STATUS) {
                        processing = processing_state(&obs.operation, obs.body.as_ref());
                    }
                }
                UploadState::Other => {}
            }
        }
        // 投稿ボタンが押せるかを見る前に窓の中へ寄せる（画像のプレビューで欄が伸びると窓の外へ出る）
        let view = collect_with(page, cancel, true)?;
        // 添付中に人間チェックへ移されたら、時間切れまで待たない
        account_check::reject_human_check(&view)?;
        reject_overlay(&view)?;
        if !escaped && covered_by_suggestions(&view) {
            escaped = true;
            press_escape(page, cancel)?;
        }
        let attached = attachment_count(&view);
        if attached > expected {
            return Err(unexpected(&format!(
                "More {}s are attached than expected. Nothing was sent.",
                kind.noun()
            )));
        }
        let counts = |pending, requests| UploadWaitCounts {
            kind,
            expected,
            finalized,
            pending,
            requests,
            processed: processing == Processing::Succeeded,
        };
        if processing == Processing::Failed {
            return Err(upload_wait_error(
                &view,
                counts(observer.in_flight().len(), observer.upload_requests_seen()),
                UploadWaitFailure::ProcessingFailed,
            ));
        }
        // 完了: 枚数が合い、画像ごとの FINALIZE が成功で、通信が残っておらず、投稿ボタンが押せる
        // （アップロードは INIT・APPEND・FINALIZE に分かれ、添付の枠は選んだ直後に出るので、
        // 要求の合間や INIT の成功だけでは完了にしない）
        if attached == expected
            && finalized >= expected
            && processing == Processing::Succeeded
            && observer.in_flight().is_empty()
            && select_post_button(&view).is_ok()
        {
            return Ok(());
        }
        // 早期失敗: 溜まりを処理し終え、枚数が合い、投稿ボタンが押せるのに、upload の要求が 1 件も見えない状態が
        // 猶予の間続いた。待っても進まないのでクリックせずに止める（時間切れとは別の理由）
        let requests = observer.upload_requests_seen();
        let unobserved = drained.complete
            && attached == expected
            && requests == 0
            && select_post_button(&view).is_ok();
        let (since, give_up) = unobserved_step(unobserved_since, unobserved, Instant::now(), grace);
        unobserved_since = since;
        if give_up {
            let pending = observer.in_flight().len();
            return Err(upload_wait_error(
                &view,
                counts(pending, requests),
                UploadWaitFailure::NoUploadRequest,
            ));
        }
        if Instant::now() >= deadline {
            let pending = observer.in_flight().len();
            let mut error = upload_wait_error(
                &view,
                counts(pending, requests),
                UploadWaitFailure::TimedOut,
            );
            if post_deadline.expired(Instant::now()) {
                error.message = format!(
                    "The {} upload did not complete within the time limit of the post. The post was not sent.",
                    kind.noun()
                );
            }
            return Err(error);
        }
    }
}

/// upload.x.com の失敗した観測 1 件を、添付の失敗のエラーにする。
/// 応答が来た拒否は X の拒否として分類し（冷却の判定が使う）、通信の失敗は分類しない
fn upload_failure(kind: MediaKind, obs: &Observation) -> AppError {
    let mut error = media_failed(
        kind,
        &format!(
            "The {} upload did not complete. The post was not sent.",
            kind.noun()
        ),
    );
    if !obs.failed
        && let Some(status) = obs.status
    {
        error.details = crate::api_rejection::x_details(status, obs.body.as_ref());
    }
    error
}

/// 「upload の要求が見えない状態」の計時を 1 周進める。`unobserved` が偽なら計時をやめ（やり直し）、
/// 真なら初めての周から数えて、猶予を過ぎたら `true`（失敗にする）
fn unobserved_step(
    since: Option<Instant>,
    unobserved: bool,
    now: Instant,
    grace: Duration,
) -> (Option<Instant>, bool) {
    if !unobserved {
        return (None, false);
    }
    let since = since.unwrap_or(now);
    (Some(since), now.saturating_duration_since(since) >= grace)
}

/// 添付の待ちが終わらなかった理由
enum UploadWaitFailure {
    /// 上限の時間を過ぎた
    TimedOut,
    /// 添付の枠は出たが、upload.x.com への要求が 1 件も見えないまま猶予が過ぎた
    NoUploadRequest,
    /// X が動画の処理の失敗を返した
    ProcessingFailed,
}

/// 添付の待ちの切り分けに使う数
struct UploadWaitCounts {
    kind: MediaKind,
    expected: usize,
    finalized: usize,
    pending: usize,
    requests: usize,
    /// X の処理が終わった（画像は常に真）
    processed: bool,
}

/// 添付が完了しなかったときのエラー。どの条件が満たされなかったかを切り分ける数だけを details に入れる
/// （URL・本文・応答の中身は入れない）
fn upload_wait_error(
    view: &PageView,
    counts: UploadWaitCounts,
    failure: UploadWaitFailure,
) -> AppError {
    let UploadWaitCounts {
        kind,
        expected,
        finalized,
        pending,
        requests,
        processed,
    } = counts;
    let noun = kind.noun();
    let (message, reason) = match failure {
        UploadWaitFailure::TimedOut => (
            format!("The {noun} upload did not complete in time. The post was not sent."),
            "timeout",
        ),
        UploadWaitFailure::NoUploadRequest => (
            format!("The {noun} upload never started. The post was not sent."),
            "noUploadRequest",
        ),
        UploadWaitFailure::ProcessingFailed => (
            format!("X could not process the {noun}. The post was not sent."),
            "processingFailed",
        ),
    };
    let mut error = media_failed(kind, &message);
    error.details = json!({
        "uploadWait": {
            "reason": reason,
            "expected": expected,
            "attached": attachment_count(view),
            "finalizedUploads": finalized,
            "pendingRequests": pending,
            "uploadRequestsSeen": requests,
            "postButtonReady": select_post_button(view).is_ok(),
            "postButton": post_button_state(view),
            "typeaheadOpen": typeahead_open(view),
            "windowHeight": view.page.height,
        }
    });
    if kind == MediaKind::Video {
        error.details["uploadWait"]["processingSucceeded"] = json!(processed);
    }
    // ボタンが 1 つだけ見つかったときは、窓に対する位置（スクロール後の上端・下端）の数も足す
    if let Some(by) = post_button_covered_by(view) {
        error.details["uploadWait"]["postButtonCoveredBy"] = json!(by);
    }
    if let [span] = view.post_buttons.as_slice() {
        error.details["uploadWait"]["postButtonTop"] = json!(span.top);
        error.details["uploadWait"]["postButtonBottom"] = json!(span.bottom);
    }
    error
}

enum UploadState {
    Ok,
    Failed,
    Other,
}

/// upload.x.com の観測 1 件が、成功・失敗・対象外のどれか
fn upload_state(obs: &Observation) -> UploadState {
    if obs.kind != RequestKind::Upload {
        return UploadState::Other;
    }
    match obs.status {
        _ if obs.failed => UploadState::Failed,
        Some(200..=299) => UploadState::Ok,
        _ => UploadState::Failed,
    }
}

// ---- 失敗の欄 ----

/// 準備段階の失敗に、固定の欄（stage・postAttempted・uploadAttempts）を足す。取消は `CANCELLED_BEFORE_POST`
fn tag_prepare(mut error: AppError, stage: &str, uploads: usize) -> AppError {
    if error.code == "BROWSER_CANCELLED" {
        error = AppError::new(
            "CANCELLED_BEFORE_POST",
            "The operation was cancelled. The post was not sent.",
        );
    }
    if !error.details.is_object() {
        error.details = json!({});
    }
    if error.details["stage"].is_null() {
        error.details["stage"] = json!(stage);
    }
    error.details["postAttempted"] = json!(false);
    error.details["uploadAttempts"] = json!(uploads);
    // 添付は既に送ったので、「何も送っていない」とは言わない
    if uploads > 0 {
        error.message = error
            .message
            .replace("Nothing was sent.", "The post was not sent.")
            .replace("Nothing was done.", "The post was not sent.");
    }
    error
}

#[cfg(test)]
mod tag_prepare_tests {
    use super::*;

    #[test]
    fn a_failure_after_the_images_were_sent_does_not_say_that_nothing_was_done() {
        for error in [
            account_check::account_mismatch(),
            account_check::human_check_required(),
        ] {
            let before = tag_prepare(error.clone(), MediaKind::Image.stage(), 0).message;
            assert!(before.contains("Nothing was"), "{before}");
            let after = tag_prepare(error, MediaKind::Image.stage(), 1).message;
            assert!(after.ends_with("The post was not sent."), "{after}");
        }
    }
}

#[cfg(test)]
mod unobserved_step_tests {
    use super::*;

    const GRACE: Duration = Duration::from_secs(15);

    #[test]
    fn the_clock_starts_on_the_first_unobserved_lap_and_gives_up_after_the_grace() {
        let t0 = Instant::now();
        let (since, give_up) = unobserved_step(None, true, t0, GRACE);
        assert_eq!((since, give_up), (Some(t0), false));
        let (since, give_up) =
            unobserved_step(since, true, t0 + GRACE - Duration::from_millis(1), GRACE);
        assert_eq!((since, give_up), (Some(t0), false));
        let (_, give_up) = unobserved_step(since, true, t0 + GRACE, GRACE);
        assert!(give_up);
    }

    #[test]
    fn a_lap_that_is_not_unobserved_stops_and_restarts_the_clock() {
        // 溜まりが未処理・枠が合わない・要求が見えた、のどれでも `unobserved` は偽
        let t0 = Instant::now();
        let (since, give_up) = unobserved_step(Some(t0), false, t0 + GRACE * 2, GRACE);
        assert_eq!((since, give_up), (None, false));
        let (since, give_up) = unobserved_step(since, true, t0 + GRACE * 2, GRACE);
        assert_eq!((since, give_up), (Some(t0 + GRACE * 2), false));
    }
}

#[cfg(test)]
mod composer_match_tests {
    use super::*;

    fn composer(value: &str) -> Candidate {
        Candidate {
            value: Some(value.to_string()),
            value_length: value.chars().count(),
            ..Candidate::default()
        }
    }

    const BODY: &str = "Title!\n\nLine two.\n\nLearn more 👇\nhttps://example.com/x\n\n#A #B";

    #[test]
    fn a_lone_carriage_return_is_a_line_break() {
        assert!(composer_matches(&composer("a\nb\n\nc"), "a\rb\r\n\rc"));
    }

    #[test]
    fn the_post_deadline_cuts_each_wait_and_the_toast_wait() {
        let start = Instant::now();
        let deadline = PostDeadline::start(start);
        let at = |secs| start + Duration::from_secs(secs);
        assert!(!deadline.expired(at(74)));
        assert!(deadline.expired(at(75)));
        assert_eq!(
            deadline.before_click(at(10), Duration::from_secs(60)),
            at(70)
        );
        assert_eq!(
            deadline.before_click(at(70), Duration::from_secs(60)),
            at(75)
        );
        assert_eq!(deadline.toast_wait(at(100)), TOAST_WAIT);
        assert_eq!(deadline.toast_wait(at(108)), Duration::from_secs(2));
        assert_eq!(deadline.toast_wait(at(130)), Duration::ZERO);

        let never = CancelSignal::never();
        let cut = || AppError::new("BROWSER_CANCELLED", "cancelled");
        assert_eq!(
            deadline.explain(cut(), &never, at(75)).code,
            "BROWSER_TIMEOUT"
        );
        assert_eq!(
            deadline.explain(cut(), &never, at(74)).code,
            "BROWSER_CANCELLED"
        );
    }

    #[test]
    fn same_blank_lines_match_and_nbsp_is_a_space() {
        assert!(composer_matches(&composer(BODY), BODY));
        assert!(composer_matches(
            &composer(&BODY.replace("two.", "two.\u{00A0}")),
            &BODY.replace("two.", "two. ")
        ));
    }

    #[test]
    fn a_mismatch_reports_visible_and_capped_values() {
        let error = composer_mismatch(&composer("a\nb\u{00A0}"), "a\n\nb");
        assert_eq!(error.details["composerValue"], "a\\nb\\u00a0");
        assert_eq!(error.details["expectedText"], "a\\n\\nb");
        assert_eq!(error.details["expectedLength"], 4);
        let long = "x".repeat(1000);
        let capped = composer_mismatch(&composer(&long), &long);
        assert_eq!(
            capped.details["composerValue"]
                .as_str()
                .unwrap()
                .chars()
                .count(),
            401
        );
    }

    #[test]
    fn a_different_blank_line_count_or_order_does_not_match() {
        assert!(!composer_matches(
            &composer(&BODY.replace("\n\n", "\n")),
            BODY
        ));
        assert!(!composer_matches(
            &composer(&BODY.replace("Line two.\n\n", "Line two.\n\n\n")),
            BODY
        ));
        assert!(!composer_matches(&composer("Line two.\n\nTitle!"), BODY));
    }
}
