//! ログイン状態と本人確認。
//!
//! 左のタブの「プロフィール」リンク（`a[data-testid=AppTabBar_Profile_Link]`）の href を、設定のユーザー名と
//! 大文字小文字を無視して照合する。ログイン前の画面（`/login`・`/i/flow/login`・入口の `/`）へ移っていたら
//! `SESSION_REQUIRED`、別のアカウントなら `ACCOUNT_MISMATCH`。画面の描画は遅れるので、判定できるまで期限つきで待つ。
//! AI 向けの `nextStep` は英語の固定文で、利用者が手でログインする窓を開く MCP ツール `login_account` を案内し、黙って諦めず利用者へ伝えるよう求める。

use std::time::{Duration, Instant};

use serde_json::json;

use crate::browser::cancel::CancelSignal;
use crate::browser::page::CdpPage;
use crate::browser::script::{self, PageView, ScriptOptions};
use crate::error::AppError;
use crate::x::urls::{is_x_host, page_area};

/// プロフィールリンクの testid
pub const PROFILE_LINK_TESTID: &str = "AppTabBar_Profile_Link";
/// 判定できるまで待つ上限
pub const SETTLE_WAIT: Duration = Duration::from_secs(20);
const POLL: Duration = Duration::from_millis(500);

/// ログイン前の入口に出るリンクの testid
const SIGNED_OUT_TESTIDS: &[&str] = &["loginButton", "signupButton", "login", "signup"];

/// 画面から読み取れたログイン状態
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SessionState {
    /// 設定のユーザー名でログインしている
    Ready,
    /// ログインしていない（ログイン画面・入口）
    SignedOut,
    /// 別のアカウントでログインしている
    Mismatch,
    /// まだ描画が終わっておらず、判定できない
    Pending,
}

/// `path` が `base` そのもの、または `base/…` か（`/loginxyz` のようなプロフィールのパスは含めない）
fn is_under(path: &str, base: &str) -> bool {
    path.strip_prefix(base)
        .is_some_and(|rest| rest.is_empty() || rest.starts_with('/'))
}

fn is_signed_out_path(path: &str) -> bool {
    let lower = path.to_lowercase();
    lower == "/"
        || ["/login", "/i/flow/login", "/i/flow/signup"]
            .iter()
            .any(|base| is_under(&lower, base))
}

/// プロフィールのリンクの行き先として認めるホスト（`x.com`・`twitter.com` と、その `www.`）
fn is_profile_host(host: &str) -> bool {
    ["x.com", "twitter.com", "www.x.com", "www.twitter.com"]
        .iter()
        .any(|h| host.eq_ignore_ascii_case(h))
}

/// 画面の候補から、ログイン状態を判定する（純粋関数）
pub fn classify(view: &PageView, expected_user: &str) -> SessionState {
    if !is_x_host(&view.page.host) {
        return SessionState::Pending;
    }
    if is_signed_out_path(&view.page.path) {
        return SessionState::SignedOut;
    }
    if let Some(link) = view
        .candidates
        .iter()
        .find(|c| c.testid == PROFILE_LINK_TESTID)
    {
        // 別のホストへ向かうリンクは本人のプロフィールとして読まない（判定保留）
        if link
            .href_host
            .as_deref()
            .is_some_and(|h| !is_profile_host(h))
        {
            return SessionState::Pending;
        }
        let user = link.href_path.as_deref().map(|p| p.trim_matches('/'));
        return match user {
            Some(u) if !u.is_empty() && !u.contains('/') => {
                if u.eq_ignore_ascii_case(expected_user) {
                    SessionState::Ready
                } else {
                    SessionState::Mismatch
                }
            }
            _ => SessionState::Pending,
        };
    }
    if view
        .candidates
        .iter()
        .any(|c| SIGNED_OUT_TESTIDS.contains(&c.testid.as_str()))
    {
        return SessionState::SignedOut;
    }
    SessionState::Pending
}

/// `login_account` を呼ぶ指示の一節。設定名が分かるときだけ `account` を付ける
/// （載せるのは設定名だけ。JSON の文字列として書く）
fn login_call(account: Option<&str>) -> String {
    match account {
        Some(name) if !name.is_empty() => {
            let name = serde_json::to_string(name).unwrap_or_default();
            format!("the login_account tool (account: {name})")
        }
        _ => "the login_account tool".to_owned(),
    }
}

/// `login_account` で開いた窓の扱い方（英語の固定文。各 `nextStep` に共通）
const WINDOW_RULES: &str = "Never type or ask for the user's X credentials yourself. Wait until the user says they are done; do not call check_session or login_account while the window is open.";

/// AI がそのまま利用者へ伝えられる `nextStep`（英語の固定文。使うツール・手順・黙って諦めない依頼を含む）。
/// `mismatch` は別のアカウントでログイン中のとき
pub fn login_next_step(account: Option<&str>, mismatch: bool) -> String {
    let call = login_call(account);
    let action = if mismatch {
        "sign out of the wrong X account and sign in as the configured account"
    } else {
        "sign in to X"
    };
    format!(
        "The user must sign in by hand; you cannot. Call {call}: it opens a Chrome window with the X sign-in page on the user's PC. Tell the user to {action} in that window and then close the window (on macOS, quit Chrome with Cmd+Q). {WINDOW_RULES} After the user is done, call this tool again. Do not give up silently: if you cannot call login_account (for example you are a subagent), report to your parent agent that the user needs to sign in."
    )
}

/// 人間チェック（`HUMAN_CHECK_REQUIRED`）の `nextStep`（英語の固定文）。解くのは本人だけで、通り抜けようとさせない
pub fn human_check_next_step(account: Option<&str>) -> String {
    let call = login_call(account);
    format!(
        "The user must solve the human check by hand; you cannot, and you must not try to get past it. Call {call}: it opens a Chrome window on the user's PC. Tell the user to solve the check in that window and then close the window (on macOS, quit Chrome with Cmd+Q). {WINDOW_RULES} After the user is done, call this tool again. Do not give up silently: if you cannot call login_account (for example you are a subagent), report to your parent agent that the user needs to solve the check."
    )
}

/// `login_account` が窓を開けたときの `nextStep`（英語の固定文）
pub fn login_window_opened_next_step(user_name: &str) -> String {
    format!(
        "A Chrome window with the X sign-in page is open on the user's PC. Tell the user to sign in to X as @{user_name} in that window and then close the window (on macOS, quit Chrome with Cmd+Q). {WINDOW_RULES} After the user is done, call check_session to confirm the sign-in."
    )
}

/// `BROWSER_PROFILE_IN_USE`（別の Chrome の窓が、同じプロファイルを使っている）の `nextStep`（英語の固定文）。
/// 窓は、`login_account` で開いたものかもしれない
pub fn profile_in_use_next_step() -> String {
    "A Chrome window without remote debugging is using this account's profile. It may be the sign-in window opened by login_account. Do not open another one. Tell the user to finish signing in and close that window (on macOS, quit Chrome with Cmd+Q), wait until the user says they are done, then call check_session (do not call login_account again) to confirm the sign-in. If you were posting or reading, call that tool again once check_session shows the sign-in works."
        .to_owned()
}

/// `SESSION_REQUIRED`・`ACCOUNT_MISMATCH`・`HUMAN_CHECK_REQUIRED` の `nextStep` を、設定名入りの文に置き換える。
/// `BROWSER_PROFILE_IN_USE` には、`nextStep` が無ければ付ける。ほかの失敗は変えない
pub fn name_login_account(error: &mut AppError, account: &str) {
    // 投稿を押した後の案内（`outcome` の `ACCOUNT_MISMATCH` など）は、呼び直しを促す文へ置き換えない
    if error.details["postAttempted"] == true {
        return;
    }
    let next_step = match error.code.as_str() {
        "SESSION_REQUIRED" => login_next_step(Some(account), false),
        "ACCOUNT_MISMATCH" => login_next_step(Some(account), true),
        "HUMAN_CHECK_REQUIRED" => human_check_next_step(Some(account)),
        "BROWSER_PROFILE_IN_USE" if error.details["nextStep"].is_null() => {
            profile_in_use_next_step()
        }
        _ => return,
    };
    if error.details.is_object() {
        error.details["nextStep"] = json!(next_step);
    }
}

/// ログインが無い・切れたときの失敗（`nextStep` は英語の固定文。設定名はサーバーが後で入れる）
pub fn session_required() -> AppError {
    AppError::new(
        "SESSION_REQUIRED",
        "The X sign-in for this account is missing or expired.",
    )
    .with_details(json!({ "nextStep": login_next_step(None, false) }))
}

/// 別のアカウントでログインしているときの失敗
pub fn account_mismatch() -> AppError {
    AppError::new(
        "ACCOUNT_MISMATCH",
        "The browser is signed in to a different X account than the configured one. Nothing was done.",
    )
    .with_details(json!({ "nextStep": login_next_step(None, true) }))
}

/// X が人間チェック（`/account/access`）を求めている。何も送っていない（準備段階の失敗なので記録も冷却もしない）。
/// 解くのは本人だけで、自動操作で通さない
pub fn human_check_required() -> AppError {
    AppError::new(
        "HUMAN_CHECK_REQUIRED",
        "X is asking for a human check on this account. Nothing was sent.",
    )
    .with_details(json!({ "nextStep": human_check_next_step(None) }))
}

pub(crate) fn reject_human_check(view: &PageView) -> Result<(), AppError> {
    if page_area(&view.page.host, &view.page.path) == "humanCheck" {
        Err(human_check_required())
    } else {
        Ok(())
    }
}

fn unexpected_screen() -> AppError {
    AppError::new(
        "BROWSER_UNEXPECTED_SCREEN",
        "The X screen did not load as expected, so the sign-in state could not be confirmed.",
    )
}

/// 読み込み済みのページで、ログイン状態を判定できるまで `wait` まで待つ。
/// 戻り値の状態は `Ready`・`SignedOut`・`Mismatch` のどれか（`Pending` のまま時間切れなら
/// `BROWSER_UNEXPECTED_SCREEN`）。最後に集めた画面の候補も返す。読み取り専用（`check_session` が使う）
pub fn observe_session(
    page: &CdpPage,
    expected_user: &str,
    wait: Duration,
    cancel: &CancelSignal,
) -> Result<(SessionState, PageView), AppError> {
    let deadline = Instant::now() + wait;
    loop {
        let view = script::collect(page, &ScriptOptions::default(), cancel)?;
        reject_human_check(&view)?;
        let state = classify(&view, expected_user);
        if state != SessionState::Pending {
            return Ok((state, view));
        }
        if Instant::now() >= deadline {
            return Err(unexpected_screen());
        }
        cancel.sleep(POLL)?;
    }
}

/// 今の画面が、設定のユーザー名でのログイン済みと判定できることを要求する（待たない）。
/// 別のアカウントは `ACCOUNT_MISMATCH`、それ以外（未ログイン・判定できない）は `SESSION_REQUIRED`。
/// 止まったタブを再開する前の確認に使う（途中でアカウントが切り替わっていないか）
pub fn require_ready(view: &PageView, expected_user: &str) -> Result<(), AppError> {
    reject_human_check(view)?;
    match classify(view, expected_user) {
        SessionState::Ready => Ok(()),
        SessionState::Mismatch => Err(account_mismatch()),
        _ => Err(session_required()),
    }
}

/// 読み込み済みのページで、ログイン状態を確かめる。判定できるまで `wait` まで待つ。
/// `Ready` 以外は失敗（`SESSION_REQUIRED`・`ACCOUNT_MISMATCH`・判定できなければ `BROWSER_UNEXPECTED_SCREEN`）。
/// 最後に集めた画面の候補を返す（呼び出し側が次の選択に使える）
pub fn ensure_signed_in(
    page: &CdpPage,
    expected_user: &str,
    wait: Duration,
    cancel: &CancelSignal,
) -> Result<PageView, AppError> {
    match observe_session(page, expected_user, wait, cancel)? {
        (SessionState::Ready, view) => Ok(view),
        (SessionState::Mismatch, _) => Err(account_mismatch()),
        _ => Err(session_required()),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::browser::script::{Candidate, PageInfo};

    fn view(host: &str, path: &str, candidates: Vec<Candidate>) -> PageView {
        PageView {
            page: PageInfo {
                host: host.into(),
                path: path.into(),
                ..PageInfo::default()
            },
            truncated: false,
            post_buttons: Vec::new(),
            candidates,
        }
    }

    fn profile(href: Option<&str>) -> Candidate {
        Candidate {
            testid: PROFILE_LINK_TESTID.into(),
            href_path: href.map(str::to_string),
            ..Candidate::default()
        }
    }

    fn linked(host: &str) -> PageView {
        let mut link = profile(Some("/alice_1"));
        link.href_host = Some(host.into());
        view("x.com", "/home", vec![link])
    }

    fn at(path: &str) -> PageView {
        view("x.com", path, vec![])
    }

    fn with_testid(path: &str, testid: &str) -> PageView {
        let candidate = Candidate {
            testid: testid.into(),
            ..Candidate::default()
        };
        view("x.com", path, vec![candidate])
    }

    mod next_step {
        use super::*;

        #[test]
        fn the_sign_in_step_points_to_login_account_without_a_command() {
            for text in [
                login_next_step(None, false),
                login_next_step(Some("main"), true),
                human_check_next_step(Some("main")),
            ] {
                assert!(text.contains("login_account"), "{text}");
                assert!(!text.contains("plumivox --login"), "{text}");
                assert!(text.contains("Do not give up silently"), "{text}");
            }
        }

        #[test]
        fn the_account_name_is_written_as_a_json_string() {
            assert!(login_next_step(Some("main"), false).contains("(account: \"main\")"));
            assert!(login_next_step(Some("a\"b"), false).contains("(account: \"a\\\"b\")"));
            assert!(!login_next_step(None, false).contains("(account:"));
        }

        #[test]
        fn a_next_step_after_the_click_is_not_replaced() {
            let mut error = AppError::new("ACCOUNT_MISMATCH", "wrong author")
                .with_details(json!({ "postAttempted": true, "nextStep": "keep" }));
            name_login_account(&mut error, "main");
            assert_eq!(error.details["nextStep"], json!("keep"));
        }

        #[test]
        fn a_human_check_screen_fails_the_ready_check_at_once() {
            let error = require_ready(&at("/account/access"), "a").unwrap_err();
            assert_eq!(error.code, "HUMAN_CHECK_REQUIRED");
        }

        #[test]
        fn a_profile_in_use_failure_gets_a_next_step_only_when_it_has_none() {
            let mut error = AppError::new("BROWSER_PROFILE_IN_USE", "in use");
            name_login_account(&mut error, "main");
            assert_eq!(error.details["nextStep"], json!(profile_in_use_next_step()));
            error.details["nextStep"] = json!("custom");
            name_login_account(&mut error, "main");
            assert_eq!(error.details["nextStep"], json!("custom"));
        }

        #[test]
        fn other_failures_keep_their_details() {
            let mut error = AppError::new("BROWSER_BUSY", "busy");
            name_login_account(&mut error, "main");
            assert!(error.details["nextStep"].is_null());
        }

        #[test]
        fn the_opened_window_step_names_the_user_and_forbids_credentials() {
            let text = login_window_opened_next_step("alice");
            assert!(
                text.contains("@alice") && text.contains("check_session"),
                "{text}"
            );
            assert!(
                text.contains("Never type or ask for the user's X credentials"),
                "{text}"
            );
        }
    }

    mod classify {
        use super::*;

        #[test]
        fn the_profile_link_of_the_configured_user() {
            let v = view("x.com", "/home", vec![profile(Some("/alice_1"))]);
            assert_eq!(classify(&v, "alice_1"), SessionState::Ready);
        }

        #[test]
        fn the_profile_link_in_another_letter_case() {
            let v = view("x.com", "/home", vec![profile(Some("/Alice_1"))]);
            assert_eq!(classify(&v, "alice_1"), SessionState::Ready);
        }

        #[test]
        fn the_profile_link_of_another_user() {
            let v = view("x.com", "/home", vec![profile(Some("/Alice_1"))]);
            assert_eq!(classify(&v, "bob"), SessionState::Mismatch);
        }

        #[test]
        fn a_profile_link_with_surrounding_slashes() {
            let v = view("x.com", "/home", vec![profile(Some("/alice_1/"))]);
            assert_eq!(classify(&v, "alice_1"), SessionState::Ready);
        }

        #[test]
        fn a_profile_link_with_a_nested_path() {
            let v = view("x.com", "/home", vec![profile(Some("/a/b"))]);
            assert_eq!(classify(&v, "a"), SessionState::Pending);
        }

        #[test]
        fn a_profile_link_with_only_a_slash() {
            let v = view("x.com", "/home", vec![profile(Some("/"))]);
            assert_eq!(classify(&v, "a"), SessionState::Pending);
        }

        #[test]
        fn a_profile_link_without_a_path() {
            let v = view("x.com", "/home", vec![profile(None)]);
            assert_eq!(classify(&v, "a"), SessionState::Pending);
        }

        #[test]
        fn a_profile_link_wins_over_a_login_button() {
            let login = Candidate {
                testid: "loginButton".into(),
                ..Candidate::default()
            };
            let v = view("x.com", "/home", vec![login, profile(Some("/alice_1"))]);
            assert_eq!(classify(&v, "alice_1"), SessionState::Ready);
        }

        #[test]
        fn a_profile_link_to_a_lookalike_host() {
            assert_eq!(
                classify(&linked("x.com.evil.test"), "alice_1"),
                SessionState::Pending
            );
        }

        #[test]
        fn a_profile_link_to_an_unrelated_host() {
            assert_eq!(
                classify(&linked("evil.test"), "alice_1"),
                SessionState::Pending
            );
        }

        #[test]
        fn a_profile_link_to_a_subdomain_that_is_not_www() {
            assert_eq!(
                classify(&linked("mobile.x.com"), "alice_1"),
                SessionState::Pending
            );
        }

        #[test]
        fn a_profile_link_to_www_x_com() {
            assert_eq!(
                classify(&linked("www.x.com"), "alice_1"),
                SessionState::Ready
            );
        }

        #[test]
        fn a_profile_link_to_twitter_com() {
            assert_eq!(
                classify(&linked("twitter.com"), "alice_1"),
                SessionState::Ready
            );
        }

        #[test]
        fn a_profile_link_to_a_host_in_another_letter_case() {
            assert_eq!(
                classify(&linked("WWW.Twitter.com"), "alice_1"),
                SessionState::Ready
            );
        }

        #[test]
        fn the_root_path_is_signed_out() {
            assert_eq!(classify(&at("/"), "a"), SessionState::SignedOut);
        }

        #[test]
        fn the_login_path() {
            assert_eq!(classify(&at("/login"), "a"), SessionState::SignedOut);
        }

        #[test]
        fn the_login_path_in_another_letter_case() {
            assert_eq!(classify(&at("/LOGIN"), "a"), SessionState::SignedOut);
        }

        #[test]
        fn the_login_flow_path() {
            assert_eq!(classify(&at("/i/flow/login"), "a"), SessionState::SignedOut);
        }

        #[test]
        fn a_page_inside_the_login_flow() {
            assert_eq!(
                classify(&at("/i/flow/login/x"), "a"),
                SessionState::SignedOut
            );
        }

        #[test]
        fn the_signup_flow_path() {
            assert_eq!(
                classify(&at("/i/flow/signup"), "a"),
                SessionState::SignedOut
            );
        }

        #[test]
        fn a_profile_path_that_only_starts_with_login() {
            assert_eq!(classify(&at("/loginxyz"), "a"), SessionState::Pending);
        }

        #[test]
        fn a_login_button_on_an_entry_page() {
            let v = with_testid("/explore", "loginButton");
            assert_eq!(classify(&v, "a"), SessionState::SignedOut);
        }

        #[test]
        fn a_page_that_has_not_rendered_yet() {
            assert_eq!(classify(&at("/home"), "a"), SessionState::Pending);
        }

        #[test]
        fn another_host_is_never_judged() {
            let v = view("evil.test", "/login", vec![]);
            assert_eq!(classify(&v, "a"), SessionState::Pending);
        }
    }
}
