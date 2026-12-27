//! `plumivox --login [--account 設定名]`。専用プロファイルの普通の Chrome を開き、X へのログインを利用者に手で
//! 行ってもらう。
//!
//! X はリモートデバッグ（`--remote-debugging-port`）や CDP 接続付きの Chrome でのログインを受け付けないことが
//! あるため、ここで開く Chrome にはポートも自動操作用のフラグも付けず、接続もしない。製品は X の資格情報・確認コード・
//! Cookie を扱わない（入力は利用者が Chrome の画面で行う）。
//!
//! 流れ: ログイン画面を開いた Chrome のプロセスが終わる（利用者が窓を閉じる）まで、時間制限なしで待つ。窓が閉じたら、
//! `check_session` と同じ経路（画面なしの Chrome で `/home` を開き、プロフィールのリンクの href と設定のユーザー名を
//! 大文字小文字を無視して照合）で本人確認を1回だけ行う。自動で再試行しない。Ctrl+C では待つのをやめて終わる
//! （Chrome は止めない。Cookie を失うため）。
//!
//! 終了コード: 成功 0、失敗（Chrome が無い・プロファイル使用中・別の Chrome の窓へ引き渡された・未ログイン・取消など）1、
//! 引数の誤り 2、ログインはできたがユーザー名の照合が合わない（別のアカウント）・確認できない 3
//! （`--setup` はこの 3 で案内する）。
//! 案内は標準出力、警告・エラーは標準エラーへ、人が読む文言は辞書から引く（stdio MCP の経路ではない）。
use crate::{
    browser::{
        BrowserError,
        cancel::CancelSignal,
        host::{BrowserHost, Purpose},
        launcher::LoginEnd,
    },
    config::{AccountStore, XAccount},
    error::AppError,
    locale::{current_command, tr, tr_with},
    x::{
        account_check::{self, PROFILE_LINK_TESTID, SETTLE_WAIT, SessionState},
        urls,
    },
};
use tokio_util::sync::CancellationToken;

/// ログインの入口。
pub const LOGIN_URL: &str = "https://x.com/i/flow/login";

/// 待ちの案内。macOS では最後の窓を閉じても Chrome は終わらないので、終了（Cmd+Q）を案内する
fn waiting_text() -> &'static str {
    if cfg!(target_os = "macos") {
        tr("cli.login.waiting_macos")
    } else {
        tr("cli.login.waiting")
    }
}

/// 窓（macOS では Chrome）が閉じた後、本人確認を始める案内。
fn verifying_text() -> &'static str {
    if cfg!(target_os = "macos") {
        tr("cli.login.verifying_macos")
    } else {
        tr("cli.login.verifying")
    }
}

const EXIT_FAILURE: i32 = 1;
const EXIT_USAGE: i32 = 2;
const EXIT_UNVERIFIED: i32 = 3;

/// 引数の解析結果（`--account` だけを受ける）。
fn parse_args(args: &[String]) -> Option<Option<String>> {
    match args {
        [] => Some(None),
        [flag, name] if flag == "--account" && !name.trim().is_empty() => {
            Some(Some(name.trim().to_owned()))
        }
        _ => None,
    }
}

/// 窓が閉じた後の本人確認の結果。
#[derive(Debug, Clone, PartialEq, Eq)]
enum Identity {
    /// 設定のユーザー名でログインしている。
    Match,
    /// 別のアカウント（リンクのユーザー名）。
    Mismatch(String),
    /// ログインしていない。
    SignedOut,
    /// 読み取れず、確認できない。
    Unknown,
}

/// ログインの手順の失敗。
#[derive(Debug)]
enum Failure {
    Browser(BrowserError),
    /// 別の Chrome がプロファイルを使っていて、起動した Chrome がその窓へ処理を渡して終わった。
    HandedOff,
    /// Chrome を開く前（プロファイルのロック待ち）に取り消された。
    CancelledEarly,
    /// 窓（macOS では Chrome）が閉じた後の本人確認中に取り消された。
    CancelledVerifying,
}

impl From<BrowserError> for Failure {
    fn from(error: BrowserError) -> Self {
        Failure::Browser(error)
    }
}

fn failure_message(failure: &Failure) -> String {
    match failure {
        Failure::Browser(BrowserError::Unavailable(_)) => tr("cli.login.chrome_not_found").into(),
        Failure::Browser(BrowserError::ProfileInUse) => tr("cli.login.profile_in_use").into(),
        Failure::Browser(BrowserError::Busy) => tr("cli.login.busy").into(),
        Failure::Browser(BrowserError::Cancelled) => tr("cli.login.cancelled").into(),
        Failure::Browser(_) => tr("cli.login.browser_error").into(),
        Failure::HandedOff => tr("cli.login.handed_off").into(),
        Failure::CancelledEarly => tr("cli.login.cancelled_early").into(),
        Failure::CancelledVerifying => tr("cli.login.cancelled_verifying").into(),
    }
}

/// 設定の読込みエラーのコードに対応する利用者の言語の文言。`config.rs` の文言は AI 向けの英語なので端末には出さない。
fn config_error_message(error: &AppError) -> String {
    match error.code.as_str() {
        "CONFIG_UNAVAILABLE" if error.message == crate::config::SETTINGS_MISSING => {
            tr_with("cli.config_missing", &[("executable", &current_command())])
        }
        "ACCOUNT_REQUIRED" => tr("cli.login.account_required").into(),
        "ACCOUNT_UNKNOWN" => tr("cli.login.account_unknown").into(),
        "ACCOUNT_DEFAULT_INVALID" => tr("cli.login.account_default_invalid").into(),
        "ACCOUNT_INVALID" => tr("cli.login.account_invalid").into(),
        "ACCOUNT_DUPLICATE" => tr("cli.login.account_duplicate").into(),
        _ => tr("cli.login.config_unavailable").into(),
    }
}

/// 画面の判定をログインの結果へ直す。別のアカウントは、プロフィールのリンクのユーザー名を添える。
fn identity_of(state: SessionState, view: &crate::browser::script::PageView) -> Identity {
    match state {
        SessionState::Ready => Identity::Match,
        SessionState::SignedOut => Identity::SignedOut,
        SessionState::Mismatch => view
            .candidates
            .iter()
            .find(|c| c.testid == PROFILE_LINK_TESTID)
            .and_then(|c| c.href_path.as_deref())
            .map(|path| path.trim_matches('/'))
            .filter(|name| !name.is_empty())
            .map_or(Identity::Unknown, |name| {
                Identity::Mismatch(name.to_owned())
            }),
        SessionState::Pending => Identity::Unknown,
    }
}

/// 画面なしの Chrome で `/home` を開き、本人を確かめる（`check_session` と同じ経路。読み取りだけ）。
fn verify(
    host: &BrowserHost,
    account: &XAccount,
    cancel: &CancelSignal,
) -> Result<Identity, BrowserError> {
    let user_name = &account.user_name;
    let observed = host.with_page(user_name, Purpose::Read, cancel, |page| {
        page.enable(cancel)?;
        page.navigate(&urls::home_url(), cancel)?;
        Ok(account_check::observe_session(
            page,
            user_name,
            SETTLE_WAIT,
            cancel,
        ))
    })?;
    match observed {
        Ok((state, view)) => Ok(identity_of(state, &view)),
        Err(_) if cancel.is_cancelled() => Err(BrowserError::Cancelled),
        // 描画が終わらず判定できなかった。
        Err(_) => Ok(Identity::Unknown),
    }
}

/// 普通の Chrome でログイン画面を開き、利用者が窓を閉じるのを待ってから、本人を1回だけ確かめる。
fn login(
    host: &BrowserHost,
    account: &XAccount,
    cancel: &CancelSignal,
) -> Result<Identity, Failure> {
    println!(
        "{}",
        tr_with(
            "cli.login.opening",
            &[("account", &account.account), ("user", &account.user_name)]
        )
    );
    let window = host
        .open_login_window(&account.user_name, LOGIN_URL, cancel)
        .map_err(|error| match error {
            BrowserError::Cancelled => Failure::CancelledEarly,
            other => Failure::from(other),
        })?;
    println!("{}", waiting_text());
    // 窓を閉じるまで待つ（プロファイルのロックは、使用中の印が付くかプロセスが終わるまで持ち、その後は手放す。本人確認が取り直す）。
    if window.wait_closed(cancel)? == LoginEnd::HandedOff {
        return Err(Failure::HandedOff);
    }
    println!("{}", verifying_text());
    verify(host, account, cancel).map_err(|error| match error {
        BrowserError::Cancelled => Failure::CancelledVerifying,
        other => Failure::from(other),
    })
}

/// 結果を利用者へ伝え、終了コードを返す。
fn report(result: &Result<Identity, Failure>, account: &XAccount) -> i32 {
    match result {
        Ok(Identity::Match) => {
            println!(
                "{}",
                tr_with("cli.login.success", &[("user", &account.user_name)])
            );
            0
        }
        Ok(Identity::Mismatch(actual)) => {
            eprintln!(
                "{}",
                tr_with(
                    "cli.login.mismatch",
                    &[("actual", actual), ("expected", &account.user_name)]
                )
            );
            EXIT_UNVERIFIED
        }
        Ok(Identity::SignedOut) => {
            eprintln!(
                "{}",
                tr_with("cli.login.not_logged_in", &[("user", &account.user_name)])
            );
            EXIT_FAILURE
        }
        Ok(Identity::Unknown) => {
            eprintln!(
                "{}",
                tr_with("cli.login.unverified", &[("user", &account.user_name)])
            );
            EXIT_UNVERIFIED
        }
        Err(failure) => {
            eprintln!("{}", failure_message(failure));
            EXIT_FAILURE
        }
    }
}

/// `plumivox --login [--account 設定名]` の入口。
pub fn run_cli(args: &[String]) -> i32 {
    let Some(requested) = parse_args(args) else {
        eprintln!("{}", tr("cli.usage"));
        return EXIT_USAGE;
    };
    let Ok(runtime) = tokio::runtime::Builder::new_multi_thread()
        .enable_all()
        .build()
    else {
        return EXIT_FAILURE;
    };
    runtime.block_on(run_account(requested, None)).code
}

/// [`run_account`] の結果。`actual` は、別のアカウントでログインしていたとき（終了コード 3）のその X ユーザー名。
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct LoginResult {
    pub code: i32,
    pub actual: Option<String>,
}

impl LoginResult {
    fn plain(code: i32) -> Self {
        Self { code, actual: None }
    }
}

/// ログインを行い、終了コードを返す。`--setup` の最後（保存した設定のパスを渡す）と [`run_cli`] が使う。
/// `requested` は設定名（無ければ既定のアカウント）、`secrets_path` は設定ファイルの指定（無ければ通常の選択順）。
pub async fn run_account(
    requested: Option<String>,
    secrets_path: Option<std::path::PathBuf>,
) -> LoginResult {
    let account = match AccountStore::new(secrets_path, None, None)
        .get_x_account(requested.as_deref())
        .await
    {
        Ok(account) => account,
        Err(error) => {
            eprintln!("{}", config_error_message(&error));
            return LoginResult::plain(EXIT_FAILURE);
        }
    };
    // Ctrl+C は取消合図にして、待ちを抜ける（Chrome は止めない）。
    let token = CancellationToken::new();
    let on_signal = token.clone();
    let signal_task = tokio::spawn(async move {
        let _ = tokio::signal::ctrl_c().await;
        on_signal.cancel();
    });
    let cancel = CancelSignal::new(token);
    let handle = account.clone();
    let result =
        tokio::task::spawn_blocking(move || login(&BrowserHost::new(None), &handle, &cancel)).await;
    signal_task.abort();
    match result {
        Ok(result) => {
            let actual = match &result {
                Ok(Identity::Mismatch(actual)) => Some(actual.clone()),
                _ => None,
            };
            LoginResult {
                code: report(&result, &account),
                actual,
            }
        }
        Err(_) => LoginResult::plain(EXIT_FAILURE),
    }
}
