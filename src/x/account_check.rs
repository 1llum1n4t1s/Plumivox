//! ログイン状態と本人確認。
//!
//! 左のタブの「プロフィール」リンク（`a[data-testid=AppTabBar_Profile_Link]`）の href を、設定のユーザー名と
//! 大文字小文字を無視して照合する。ログイン前の画面（`/login`・`/i/flow/login`・入口の `/`）へ移っていたら
//! `SESSION_REQUIRED`、別のアカウントなら `ACCOUNT_MISMATCH`。画面の描画は遅れるので、判定できるまで期限つきで待つ。
//! AI 向けの `nextStep` は英語の固定文で、CLI のコマンド名は書かない。

use std::time::{Duration, Instant};

use serde_json::json;

use crate::browser::cancel::CancelSignal;
use crate::browser::page::CdpPage;
use crate::browser::script::{self, PageView, ScriptOptions};
use crate::error::AppError;
use crate::x::urls::is_x_host;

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

/// ログインが無い・切れたときの失敗（`nextStep` は英語の固定文）
pub fn session_required() -> AppError {
    AppError::new(
        "SESSION_REQUIRED",
        "The X sign-in for this account is missing or expired.",
    )
    .with_details(json!({
        "nextStep": "Ask the user to run the Plumivox sign-in on this PC, then call this tool again."
    }))
}

/// 別のアカウントでログインしているときの失敗
pub fn account_mismatch() -> AppError {
    AppError::new(
        "ACCOUNT_MISMATCH",
        "The browser is signed in to a different X account than the configured one. Nothing was done.",
    )
    .with_details(json!({
        "nextStep": "Ask the user to run the Plumivox sign-in on this PC with the configured account, then call this tool again."
    }))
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

    #[test]
    fn matches_the_profile_link_without_regard_to_case() {
        let ok = view("x.com", "/home", vec![profile(Some("/Alice_1"))]);
        assert_eq!(classify(&ok, "alice_1"), SessionState::Ready);
        assert_eq!(classify(&ok, "bob"), SessionState::Mismatch);
        let odd = view("x.com", "/home", vec![profile(Some("/a/b"))]);
        assert_eq!(classify(&odd, "a"), SessionState::Pending);
        let none = view("x.com", "/home", vec![profile(None)]);
        assert_eq!(classify(&none, "a"), SessionState::Pending);
    }

    #[test]
    fn a_profile_link_to_another_host_is_not_judged() {
        let linked = |host: &str| {
            let mut link = profile(Some("/alice_1"));
            link.href_host = Some(host.into());
            view("x.com", "/home", vec![link])
        };
        for host in ["evil.test", "x.com.evil.test", "mobile.x.com"] {
            assert_eq!(
                classify(&linked(host), "alice_1"),
                SessionState::Pending,
                "{host}"
            );
        }
        for host in ["x.com", "www.x.com", "twitter.com", "WWW.Twitter.com"] {
            assert_eq!(
                classify(&linked(host), "alice_1"),
                SessionState::Ready,
                "{host}"
            );
        }
    }

    #[test]
    fn login_screens_and_entry_pages_are_signed_out() {
        for path in ["/", "/login", "/i/flow/login", "/i/flow/login/x"] {
            assert_eq!(
                classify(&view("x.com", path, vec![]), "a"),
                SessionState::SignedOut,
                "{path}"
            );
        }
        let entry = Candidate {
            testid: "loginButton".into(),
            ..Candidate::default()
        };
        assert_eq!(
            classify(&view("x.com", "/explore", vec![entry]), "a"),
            SessionState::SignedOut
        );
        // `/login` で始まるだけのプロフィールのパスは未ログイン扱いにしない
        assert_eq!(
            classify(&view("x.com", "/loginxyz", vec![]), "a"),
            SessionState::Pending
        );
        // 描画前・別ホストは判定しない
        assert_eq!(
            classify(&view("x.com", "/home", vec![]), "a"),
            SessionState::Pending
        );
        assert_eq!(
            classify(&view("evil.test", "/login", vec![]), "a"),
            SessionState::Pending
        );
    }
}
