//! 専用プロファイルの Chrome の寿命と同時実行。
//!
//! - プロファイル: X ユーザー名ごと。`<データルート>/browser/<sha256("browser\n"+小文字ユーザー名) の先頭16桁>/`。
//!   データルートは `PLUMIVOX_STATE_DIR` に従う（セッション保存と同じ解決）。本人限定の権限・リンク拒否
//! - 排他: 同フォルダーの `plumivox-profile.lock`（OS の排他ロック）で、起動・接続・1回の操作・閉じる判断を直列化する。
//!   待ちの上限は読み取り 20 秒・投稿 30 秒で、超えたら `Busy`。共有の常駐プロセスは置かない
//! - 操作ごとに自分のタブを作り（`Target.createTarget` → `attachToTarget`）、終わったら閉じる
//! - 画面なしで、残りのページタブ（`sessions.json` に記録された期限内のタブ）が無ければ `Browser.close`
//! - `sessions.json`: 操作の後も残すタブ（targetId・pid・期限だけ）。他のプロセスが、期限切れ・pid 消滅・実体の無いタブを片付ける
//! - ログイン用（`--login`）の口は [`BrowserHost::open_login_window`]（ポートも CDP も無い普通の Chrome。窓が閉じるまで待つ）。
//!   MCP の `login_account` は [`BrowserHost::open_login_window_in_background`]（同じ窓を開き、閉じるのは待たずに返す）

use std::collections::HashSet;
use std::fs::File;
use std::io::Write;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::{Duration, Instant};

use serde::{Deserialize, Serialize};
use serde_json::{Value, json};

use super::BrowserError;
use super::cancel::CancelSignal;
use super::cdp::{CdpClient, DEFAULT_TIMEOUT};
use super::chrome::find_chrome;
use super::launcher::{
    ChromeInstance, ChromeLaunchOptions, LoginChrome, LoginEnd, attach_existing,
    headless_ua_override_params, launch_login_chrome, launch_or_attach, process_alive,
    profile_in_use, visible_user_agent,
};
use super::page::CdpPage;
use crate::error::AppError;
use crate::storage::{
    bounded_read, is_link, new_private_file, now_unix, private_directory, state_root,
    validate_directory,
};

type Result<T> = std::result::Result<T, BrowserError>;

/// 読み取り系の操作がプロファイルのロックを待つ上限
pub const READ_LOCK_WAIT: Duration = Duration::from_secs(20);
/// 投稿の操作がプロファイルのロックを待つ上限
pub const POST_LOCK_WAIT: Duration = Duration::from_secs(30);

const LOCK_FILE: &str = "plumivox-profile.lock";
const SESSIONS_FILE: &str = "sessions.json";
/// `sessions.json` に持つタブの上限
const MAX_TABS: usize = 64;

/// 操作の種類（ロックの待ち上限が違う）
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Purpose {
    Read,
    Post,
}

/// X ユーザー名ごとのプロファイルの置き場の名前（sha256 の先頭16桁）
pub fn profile_key(user_name: &str) -> String {
    let digest = crate::storage::hash(&format!("browser\n{}", user_name.to_lowercase()));
    digest[..16].to_string()
}

fn storage_error(_: AppError) -> BrowserError {
    BrowserError::Io("the browser profile location is unavailable".to_string())
}

/// ブラウザ操作の入口
#[derive(Debug, Clone)]
pub struct BrowserHost {
    state_directory: Option<PathBuf>,
    lock_wait: Option<Duration>,
}

impl BrowserHost {
    /// `state_directory` は内部起動設定の値（`PLUMIVOX_STATE_DIR` があればそちらが優先）
    pub fn new(state_directory: Option<PathBuf>) -> BrowserHost {
        BrowserHost {
            state_directory,
            lock_wait: None,
        }
    }

    /// ロックの待ち上限を固定する（試験用。読み取り・投稿の既定値を置き換える）
    #[doc(hidden)]
    pub fn with_lock_wait(mut self, wait: Duration) -> BrowserHost {
        self.lock_wait = Some(wait);
        self
    }

    fn browser_root(&self) -> Result<PathBuf> {
        state_root(self.state_directory.clone())
            .map(|root| root.join("browser"))
            .ok_or_else(|| BrowserError::Io("no state directory is available".to_string()))
    }

    /// プロファイルのフォルダーの場所（作らない）
    pub fn profile_path(&self, user_name: &str) -> Result<PathBuf> {
        Ok(self.browser_root()?.join(profile_key(user_name)))
    }

    /// プロファイルのフォルダーがあるか（`list_accounts` の `browserProfile` 用。作らない）
    pub fn profile_exists(&self, user_name: &str) -> bool {
        self.profile_path(user_name)
            .and_then(|p| Ok(std::fs::symlink_metadata(p)?))
            .is_ok_and(|m| m.is_dir() && !is_link(&m))
    }

    /// プロファイルのフォルダーを用意して返す。
    ///
    /// 新しく作るときだけ本人限定の権限にする（Windows の保護付き DACL は子へ継承され、作成済みの
    /// Chrome のプロファイルへ付け直すと全ファイルを辿るため、既存には適用しない）。
    /// 既存でもリンク・フォルダー以外なら拒否する
    pub fn profile_dir(&self, user_name: &str) -> Result<PathBuf> {
        let profile = self.profile_path(user_name)?;
        validate_directory(&profile).map_err(storage_error)?;
        let browser = profile
            .parent()
            .ok_or_else(|| BrowserError::Io("invalid browser profile location".to_string()))?;
        for dir in [browser, profile.as_path()] {
            let existed = ensure_plain_directory(dir)?;
            if !existed {
                private_directory(dir).map_err(storage_error)?;
            }
        }
        Ok(profile)
    }

    fn lock_wait_for(&self, purpose: Purpose) -> Duration {
        // 試験用ビルドだけが、環境変数でロックの待ち上限を短くできる（他のプロセスが使用中の場面を待たせないため）
        #[cfg(feature = "test-fixture")]
        if let Some(wait) = crate::test_support::env_ms("PLUMIVOX_BROWSER_LOCK_WAIT_MS") {
            return wait;
        }
        self.lock_wait.unwrap_or(match purpose {
            Purpose::Read => READ_LOCK_WAIT,
            Purpose::Post => POST_LOCK_WAIT,
        })
    }

    /// 自分のタブを作って `f` を実行し、終わったらタブを閉じる。
    /// 画面なしで、残りのページタブが無ければ Chrome も閉じる
    pub fn with_page<T>(
        &self,
        user_name: &str,
        purpose: Purpose,
        cancel: &CancelSignal,
        f: impl FnOnce(&CdpPage) -> Result<T>,
    ) -> Result<T> {
        self.with_page_kept(user_name, purpose, cancel, |page| Ok((f(page)?, None)))
    }

    /// [`with_page`](Self::with_page) の、タブを残せる版。`f` が `Some(期間)` を返すと、タブを閉じず
    /// `sessions.json` に（このプロセスの pid・期限つきで）記録する。期限を過ぎたタブは、次の操作が閉じる
    pub fn with_page_kept<T>(
        &self,
        user_name: &str,
        purpose: Purpose,
        cancel: &CancelSignal,
        f: impl FnOnce(&CdpPage) -> Result<(T, Option<Duration>)>,
    ) -> Result<T> {
        let dir = self.profile_dir(user_name)?;
        let _lock = ProfileLock::acquire(&dir, self.lock_wait_for(purpose), cancel)?;
        let mut chrome = launch_or_attach(
            &ChromeLaunchOptions {
                chrome_path: find_chrome()?,
                user_data_dir: dir.clone(),
                headless: true,
            },
            cancel,
        )?;
        let client = match CdpClient::connect(chrome.browser_ws_url()) {
            Ok(client) => client,
            Err(e) => {
                if chrome.owned_by_tool() {
                    chrome.close(None);
                }
                return Err(e);
            }
        };
        let mut op = Operation::default();
        let result = run_operation(&client, cancel, &mut op, f);
        let settled = settle(&dir, &mut chrome, &client, &op);
        client.close();
        let value = result?;
        settled?;
        Ok(value)
    }

    /// 残したタブ（`with_page_kept` で記録したもの）へつなぎ直して `f` を実行する（AI の汎用操作用）。
    ///
    /// - ロックの下で、`sessions.json` の記録（このプロセスの pid・期限内）と、起動済みの画面なしの Chrome に
    ///   そのタブが実在することを確かめる。Chrome は起動しない。無ければ `Ok(None)`（タブは無い）
    /// - 接続のたびに CDP のセッションが新しくなるので、UA の上書きはここで掛け直す。
    ///   Page・Network の有効化と観測は `f` の側でやり直す
    /// - `f` が `Some(期間)` を返すと期限を延ばして残し、`None` なら閉じる（失敗でも閉じる）。
    ///   画面ありの Chrome なら `ProfileInUse`（操作も閉じもしない）
    pub fn with_existing_page<T>(
        &self,
        user_name: &str,
        purpose: Purpose,
        target_id: &str,
        cancel: &CancelSignal,
        f: impl FnOnce(&CdpPage) -> Result<(T, Option<Duration>)>,
    ) -> Result<Option<T>> {
        if !valid_target_id(target_id) || !self.profile_exists(user_name) {
            return Ok(None);
        }
        let dir = self.profile_path(user_name)?;
        let _lock = ProfileLock::acquire(&dir, self.lock_wait_for(purpose), cancel)?;
        if !is_own_live_tab(&dir, target_id) {
            return Ok(None);
        }
        let Some((mut chrome, client)) = attach_running(&dir, cancel)? else {
            // Chrome は既に終わっている。残っている記録はすべて古い
            let _ = write_tabs(&dir, &[]);
            return Ok(None);
        };
        let mut op = Operation::default();
        let result = run_existing(&client, cancel, &mut op, target_id, f);
        let settled = settle(&dir, &mut chrome, &client, &op);
        client.close();
        let value = result?;
        settled?;
        Ok(value)
    }

    /// このプロセスが残したタブ（`targets`）を閉じ、期限切れ・pid 消滅のタブも片付けて、
    /// 画面なしで残りのタブが無ければ Chrome を閉じる。Chrome が動いていなければ記録を空にするだけ。
    /// 記録に無い・他のプロセスのタブは閉じない。画面ありの Chrome には触れない
    pub fn close_kept_tabs(
        &self,
        user_name: &str,
        targets: &[String],
        cancel: &CancelSignal,
    ) -> Result<()> {
        if !self.profile_exists(user_name) {
            return Ok(());
        }
        let dir = self.profile_path(user_name)?;
        close_tabs_in(&dir, targets, self.lock_wait_for(Purpose::Read), cancel)
    }

    /// 起動時の掃除: すべてのプロファイルの `sessions.json` を見て、片付ける対象（期限切れ・上限超え・
    /// 記録したプロセスがもういないタブ）がある分だけ、画面なしの Chrome に接続して閉じる。
    /// 強制終了されたプロセスが残したタブと Chrome を、次の起動で片付けるため。
    /// 片付ける対象が無いプロファイル（他のプロセスが使用中のものを含む）には触れない（Chrome も起動しない）。
    /// ロックが取れないプロファイルは飛ばす（その使用者が自分の操作の後始末で片付ける）。失敗は無視する
    pub fn reap_stale(&self, cancel: &CancelSignal) {
        let Ok(root) = self.browser_root() else {
            return;
        };
        let Ok(entries) = std::fs::read_dir(&root) else {
            return;
        };
        let now = now_unix();
        for entry in entries.flatten() {
            let dir = entry.path();
            let is_plain =
                std::fs::symlink_metadata(&dir).is_ok_and(|m| m.is_dir() && !is_link(&m));
            if is_plain && read_tabs(&dir).iter().any(|t| is_stale(t, now)) {
                let _ = close_tabs_in(&dir, &[], REAP_LOCK_WAIT, cancel);
            }
        }
    }

    /// ログイン用の普通の Chrome（ポートなし・CDP なし）を `url` を開いて起動する（`--login` 用）。
    /// ロックは返す `LoginWindow` が持ち、[`LoginWindow::wait_closed`] の中で、使用中の印が付くか
    /// 起動したプロセスが終わったときに手放す（起動が遅くても時間切れでは手放さない）。
    /// このプロファイルの画面なしの Chrome（Plumivox が起動したもの）が残っていたら、正常に閉じてから起動する。
    /// それ以外の Chrome（デバッグポート付きの画面ありを含む）が使っていれば `ProfileInUse`
    pub fn open_login_window(
        &self,
        user_name: &str,
        url: &str,
        cancel: &CancelSignal,
    ) -> Result<LoginWindow> {
        let dir = self.profile_dir(user_name)?;
        let lock = ProfileLock::acquire(&dir, self.lock_wait_for(Purpose::Post), cancel)?;
        let chrome_path = find_chrome()?;
        if let Some((mut chrome, client)) = attach_running(&dir, cancel)? {
            let headless = visible_user_agent(&client, cancel);
            if !matches!(headless, Ok(Some(_))) {
                client.close();
                return Err(headless.err().unwrap_or(BrowserError::ProfileInUse));
            }
            chrome.close(Some(&client));
            client.close();
        }
        if profile_in_use(&dir) {
            return Err(BrowserError::ProfileInUse);
        }
        let chrome = launch_login_chrome(&chrome_path, &dir, url)?;
        // ロックは `LoginWindow` が持ち、使用中の印が付くかプロセスが終わるまで手放さない（起動が遅くても、
        // ほかの操作が同じプロファイルで画面なしの Chrome を起動しない）。印が付いた後のほかの操作は、
        // ロック待ちではなく `ProfileInUse` を受け取る
        Ok(LoginWindow { chrome, lock })
    }

    /// MCP の `login_account` 用。[`Self::open_login_window`] で窓を開き、窓が閉じるのは待たずに返す。
    ///
    /// 窓を閉じるまでの待ち（[`LoginWindow::wait_closed_notifying`]）は背景のスレッドへ渡す。ロックはそのスレッドが
    /// 持ち、使用中の印が付くかプロセスが終わるまで手放さない（時間切れでは手放さない）。同じスレッドが Chrome の
    /// プロセスも回収する。取消でも Chrome は止めない（待つのをやめるだけ）。
    /// 返すのは、印が付いて少し待っても窓が残っているとき（または印を待つ上限を過ぎたとき）。
    /// 先に終わったら失敗にする（別の Chrome の窓へ引き渡された＝`ProfileInUse`、すぐ閉じた＝`Unavailable`）。
    /// 本人確認はしない（利用者が窓を閉じた後に `check_session` で行う）。標準出力へは何も書かない。
    pub fn open_login_window_in_background(
        &self,
        user_name: &str,
        url: &str,
        cancel: &CancelSignal,
    ) -> Result<()> {
        let window = self.open_login_window(user_name, url, cancel)?;
        let (sender, receiver) = std::sync::mpsc::channel();
        std::thread::Builder::new()
            .name("plumivox-login-window".to_string())
            .spawn(move || {
                let released = sender.clone();
                let end = window.wait_closed_notifying(&CancelSignal::never(), &mut || {
                    let _ = released.send(LoginEvent::Released);
                });
                let _ = sender.send(LoginEvent::Ended(end));
            })
            .map_err(|_| {
                BrowserError::Io("the sign-in window thread could not start".to_string())
            })?;
        let started = Instant::now();
        let mut settle_until: Option<Instant> = None;
        loop {
            cancel.check()?;
            let limit = settle_until.unwrap_or(started + LOGIN_START_WAIT);
            let now = Instant::now();
            if now >= limit {
                return Ok(());
            }
            match receiver.recv_timeout((limit - now).min(Duration::from_millis(100))) {
                Ok(LoginEvent::Released) => {
                    settle_until = Some(Instant::now() + LOGIN_SETTLE_WAIT);
                }
                Ok(LoginEvent::Ended(end)) => {
                    return Err(match end {
                        Ok(LoginEnd::HandedOff) => BrowserError::ProfileInUse,
                        Ok(LoginEnd::Closed) => BrowserError::Unavailable(
                            "Chrome closed right after it started".to_string(),
                        ),
                        Err(error) => error,
                    });
                }
                Err(std::sync::mpsc::RecvTimeoutError::Timeout) => {}
                Err(std::sync::mpsc::RecvTimeoutError::Disconnected) => {
                    return Err(BrowserError::Io(
                        "the sign-in window thread ended unexpectedly".to_string(),
                    ));
                }
            }
        }
    }
}

/// `open_login_window_in_background` が、使用中の印が付くのを待つ上限（超えたら窓は開いたものとして返す）
const LOGIN_START_WAIT: Duration = Duration::from_secs(15);
/// 印が付いた後、窓がすぐ終わらない（引き渡し・起動の失敗ではない）ことを確かめる時間
const LOGIN_SETTLE_WAIT: Duration = Duration::from_millis(1500);

/// 背景スレッドから、窓を開く側へ知らせる出来事
enum LoginEvent {
    /// ロックを手放した（使用中の印が付いた、またはプロセスが終わった）
    Released,
    /// Chrome のプロセスが終わった
    Ended(Result<LoginEnd>),
}

/// 起動時の掃除がロックを待つ上限（使用中のプロファイルは飛ばす）
const REAP_LOCK_WAIT: Duration = Duration::from_secs(2);

/// `dir` のプロファイルで、このプロセスが残したタブ（`targets`）を閉じ、片付けと Chrome の終了を判断する
fn close_tabs_in(
    dir: &Path,
    targets: &[String],
    lock_wait: Duration,
    cancel: &CancelSignal,
) -> Result<()> {
    let _lock = ProfileLock::acquire(dir, lock_wait, cancel)?;
    let Some((mut chrome, client)) = attach_running(dir, cancel)? else {
        let _ = write_tabs(dir, &[]);
        return Ok(());
    };
    let outcome = (|| -> Result<()> {
        if visible_user_agent(&client, cancel)?.is_none() {
            return Ok(());
        }
        let pid = std::process::id();
        let mut tabs = read_tabs(dir);
        let mine: Vec<String> = tabs
            .iter()
            .filter(|t| t.pid == pid && targets.contains(&t.target_id))
            .map(|t| t.target_id.clone())
            .collect();
        tabs.retain(|t| !mine.contains(&t.target_id));
        for id in &mine {
            close_target(&client, id, &CancelSignal::never());
        }
        // 記録を書けなくても、閉じ終えたタブは次の片付けで「実体なし」として消える
        let _ = write_tabs(dir, &tabs);
        let op = Operation {
            headless: Some(true),
            ..Operation::default()
        };
        settle(dir, &mut chrome, &client, &op)
    })();
    client.close();
    outcome
}

/// 起動または接続して、CDP に繋ぐ。繋げなければ、自分が起動した Chrome は閉じる
fn connect_chrome(
    options: &ChromeLaunchOptions,
    cancel: &CancelSignal,
) -> Result<(ChromeInstance, Arc<CdpClient>)> {
    let mut chrome = launch_or_attach(options, cancel)?;
    match CdpClient::connect(chrome.browser_ws_url()) {
        Ok(client) => Ok((chrome, client)),
        Err(e) => {
            if chrome.owned_by_tool() {
                chrome.close(None);
            }
            Err(e)
        }
    }
}

/// ログイン用に開いた普通の Chrome。手放しても Chrome は止めない
pub struct LoginWindow {
    chrome: LoginChrome,
    /// 起動の間のプロファイルのロック。印が付くかプロセスが終わるまで持つ
    lock: ProfileLock,
}

impl LoginWindow {
    /// 利用者が窓を閉じる（Chrome のプロセスが終わる）まで待つ。時間制限なし。
    /// 使用中の印が付いたとき、またはプロセスが終わったときに、ロックを手放す。
    /// 取消では待つのをやめて `Cancelled`（Chrome は止めない。ロックは手放す）
    pub fn wait_closed(self, cancel: &CancelSignal) -> Result<LoginEnd> {
        self.wait_closed_notifying(cancel, &mut || {})
    }

    /// [`Self::wait_closed`] と同じ。加えて、ロックを手放した直後に `on_release` を 1 回呼ぶ
    pub fn wait_closed_notifying(
        self,
        cancel: &CancelSignal,
        on_release: &mut dyn FnMut(),
    ) -> Result<LoginEnd> {
        let Self { mut chrome, lock } = self;
        let mut lock = Some(lock);
        chrome.wait_closed_releasing(cancel, &mut || {
            drop(lock.take());
            on_release();
        })
    }
}

/// 1回の操作で作ったタブなどの記録（後始末に使う）
#[derive(Default)]
struct Operation {
    target_id: Option<String>,
    keep: Option<Duration>,
    headless: Option<bool>,
}

/// タブを作って `f` を呼ぶ。作ったタブ・保持の指定は `op` に残す（失敗しても後始末できるように）
fn run_operation<T>(
    client: &Arc<CdpClient>,
    cancel: &CancelSignal,
    op: &mut Operation,
    f: impl FnOnce(&CdpPage) -> Result<(T, Option<Duration>)>,
) -> Result<T> {
    let visible_ua = visible_user_agent(client, cancel)?;
    op.headless = Some(visible_ua.is_some());
    if visible_ua.is_none() {
        // 画面ありの Chrome（利用者がそのウィンドウでログイン中かもしれない）は、操作も閉じもしない
        return Err(BrowserError::ProfileInUse);
    }
    let created = client.send_with_cancel(
        "Target.createTarget",
        Some(json!({ "url": "about:blank" })),
        None,
        DEFAULT_TIMEOUT,
        Some(cancel),
    )?;
    let target_id = text_field(&created, "targetId")?;
    op.target_id = Some(target_id.clone());
    let page = attach_page(client, target_id, visible_ua.as_deref(), cancel)?;
    let (value, keep) = f(&page)?;
    op.keep = keep;
    Ok(value)
}

/// 既にあるタブへ接続する（`Target.attachToTarget`）。画面なしの Chrome の UA は掛け直す
fn attach_page(
    client: &Arc<CdpClient>,
    target_id: String,
    visible_ua: Option<&str>,
    cancel: &CancelSignal,
) -> Result<CdpPage> {
    let attached = client.send_with_cancel(
        "Target.attachToTarget",
        Some(json!({ "targetId": target_id, "flatten": true })),
        None,
        DEFAULT_TIMEOUT,
        Some(cancel),
    )?;
    let page = CdpPage::new(
        client.clone(),
        text_field(&attached, "sessionId")?,
        target_id,
    );
    if let Some(ua) = visible_ua {
        page.send(
            "Emulation.setUserAgentOverride",
            Some(headless_ua_override_params(ua)),
            DEFAULT_TIMEOUT,
            cancel,
        )?;
    }
    Ok(page)
}

/// 残したタブへつなぎ直して `f` を呼ぶ。作業中のタブは `op` に残す（失敗しても後始末できるように）
fn run_existing<T>(
    client: &Arc<CdpClient>,
    cancel: &CancelSignal,
    op: &mut Operation,
    target_id: &str,
    f: impl FnOnce(&CdpPage) -> Result<(T, Option<Duration>)>,
) -> Result<Option<T>> {
    let visible_ua = visible_user_agent(client, cancel)?;
    op.headless = Some(visible_ua.is_some());
    if visible_ua.is_none() {
        return Err(BrowserError::ProfileInUse);
    }
    let alive = page_target_ids(client, cancel).is_some_and(|ids| ids.contains(target_id));
    if !alive {
        return Ok(None);
    }
    op.target_id = Some(target_id.to_string());
    let page = attach_page(client, target_id.to_string(), visible_ua.as_deref(), cancel)?;
    let (value, keep) = f(&page)?;
    op.keep = keep;
    Ok(Some(value))
}

/// 起動済みの Chrome に接続する（起動はしない）。動いていなければ `None`
fn attach_running(
    dir: &Path,
    cancel: &CancelSignal,
) -> Result<Option<(ChromeInstance, Arc<CdpClient>)>> {
    if attach_existing(dir).is_none() {
        return Ok(None);
    }
    let options = ChromeLaunchOptions {
        chrome_path: find_chrome()?,
        user_data_dir: dir.to_path_buf(),
        headless: true,
    };
    connect_chrome(&options, cancel).map(Some)
}

/// `sessions.json` に、このプロセスが残した期限内のタブとして記録されているか
fn is_own_live_tab(dir: &Path, target_id: &str) -> bool {
    let now = now_unix();
    let pid = std::process::id();
    read_tabs(dir)
        .iter()
        .any(|t| t.target_id == target_id && t.pid == pid && !is_stale(t, now))
}

fn text_field(value: &Value, key: &str) -> Result<String> {
    value
        .get(key)
        .and_then(Value::as_str)
        .map(str::to_string)
        .ok_or_else(|| BrowserError::Cdp("an unexpected CDP response".to_string()))
}

/// 操作の後始末（取消されていても行う。失敗は無視し、次の操作の片付けに任せる）。
/// 1. 自分のタブを閉じる（残す指定なら `sessions.json` へ記録する）
/// 2. 期限切れ・pid 消滅・実体の無いタブを片付ける
/// 3. 画面なしで、残りのタブが無ければ Chrome を閉じる
///
/// 残す指定のタブを記録できなかったときは、そのタブを閉じて `Err` を返す（他の失敗は無視する）
fn settle(
    dir: &Path,
    chrome: &mut ChromeInstance,
    client: &Arc<CdpClient>,
    op: &Operation,
) -> Result<()> {
    let never = CancelSignal::never();
    let mut tabs = read_tabs(dir);
    let mut kept_id = None;
    if let Some(target_id) = &op.target_id {
        match op.keep {
            Some(ttl) => {
                // 延長のときは、最初に残した時刻を引き継ぐ（上限を数え直さない）
                let created_at = tabs
                    .iter()
                    .find(|t| &t.target_id == target_id && t.created_at > 0)
                    .map_or_else(now_unix, |t| t.created_at);
                tabs.retain(|t| &t.target_id != target_id);
                tabs.push(TabRecord {
                    target_id: target_id.clone(),
                    pid: std::process::id(),
                    expires_at: now_unix().saturating_add(ttl.as_secs().max(1)),
                    created_at,
                });
                kept_id = Some(target_id.as_str());
            }
            None => {
                close_target(client, target_id, &never);
                // 閉じる要求の直後は一覧にまだ載っていることがある。記録に残すと、誰も片付けない Chrome が動き続ける
                tabs.retain(|t| &t.target_id != target_id);
            }
        }
    }
    let existing = page_target_ids(client, &never);
    let now = now_unix();
    let mut remaining = Vec::new();
    for tab in tabs.drain(..) {
        let stale = is_stale(&tab, now);
        let gone = existing
            .as_ref()
            .is_some_and(|ids| !ids.contains(&tab.target_id));
        if stale && !gone {
            close_target(client, &tab.target_id, &never);
        }
        if !stale && !gone {
            remaining.push(tab);
        }
    }
    let mut record_failed = false;
    if write_tabs(dir, &remaining).is_err()
        && let Some(id) = kept_id
    {
        // 記録できないタブは、誰も片付けられないので閉じる
        close_target(client, id, &never);
        remaining.retain(|t| t.target_id != id);
        record_failed = true;
    }
    let headless = match op.headless {
        Some(h) => h,
        None => visible_user_agent(client, &never).is_ok_and(|ua| ua.is_some()),
    };
    if headless && remaining.is_empty() {
        chrome.close(Some(client));
    }
    if record_failed {
        return Err(BrowserError::Io(
            "cannot record the kept browser tab".to_string(),
        ));
    }
    Ok(())
}

fn close_target(client: &CdpClient, target_id: &str, cancel: &CancelSignal) {
    let _ = client.send_with_cancel(
        "Target.closeTarget",
        Some(json!({ "targetId": target_id })),
        None,
        Duration::from_secs(10),
        Some(cancel),
    );
}

/// 今あるページのターゲット ID（取れなければ None）
fn page_target_ids(client: &CdpClient, cancel: &CancelSignal) -> Option<HashSet<String>> {
    let result = client
        .send_with_cancel(
            "Target.getTargets",
            None,
            None,
            Duration::from_secs(10),
            Some(cancel),
        )
        .ok()?;
    Some(
        result
            .get("targetInfos")?
            .as_array()?
            .iter()
            .filter(|t| t.get("type").and_then(Value::as_str) == Some("page"))
            .filter_map(|t| t.get("targetId").and_then(Value::as_str))
            .map(str::to_string)
            .collect(),
    )
}

/// フォルダーを（無ければ作って）確かめる。リンク・フォルダー以外は拒否する。既にあったかを返す
fn ensure_plain_directory(dir: &Path) -> Result<bool> {
    let existed = match std::fs::symlink_metadata(dir) {
        Ok(meta) if meta.is_dir() && !is_link(&meta) => true,
        Ok(_) => {
            return Err(BrowserError::Io(
                "the browser profile location is not a plain folder".to_string(),
            ));
        }
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => {
            std::fs::create_dir_all(dir)?;
            false
        }
        Err(e) => return Err(e.into()),
    };
    Ok(existed)
}

/// `sessions.json` の1件（固定欄だけ）
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct TabRecord {
    #[serde(rename = "targetId")]
    target_id: String,
    pid: u32,
    /// UNIX 秒
    #[serde(rename = "expiresAt")]
    expires_at: u64,
    /// 最初に残した時刻（UNIX 秒。0 は不明）。延長を繰り返しても [`MAX_KEPT_LIFETIME`] を超えて残さない
    #[serde(rename = "createdAt", default)]
    created_at: u64,
}

/// 残したタブを、延長を繰り返しても残す上限（最初に残してから）
const MAX_KEPT_LIFETIME: Duration = Duration::from_secs(30 * 60);

/// 片付ける対象か: 期限切れ・最初に残してから上限を超えた・記録したプロセスがもういない
fn is_stale(tab: &TabRecord, now: u64) -> bool {
    tab.expires_at <= now
        || (tab.created_at > 0 && now.saturating_sub(tab.created_at) > MAX_KEPT_LIFETIME.as_secs())
        || !process_alive(tab.pid)
}

#[derive(Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct SessionsFile {
    tabs: Vec<TabRecord>,
}

fn valid_target_id(id: &str) -> bool {
    (1..=64).contains(&id.len())
        && id
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || b == b'-' || b == b'_')
}

/// 読めない・壊れている・リンクなら空として扱う（次の書き込みで作り直す）
fn read_tabs(dir: &Path) -> Vec<TabRecord> {
    let path = dir.join(SESSIONS_FILE);
    match std::fs::symlink_metadata(&path) {
        Ok(meta) if meta.is_file() && !is_link(&meta) => {}
        _ => return Vec::new(),
    }
    let Ok(bytes) = bounded_read(&path) else {
        return Vec::new();
    };
    serde_json::from_slice::<SessionsFile>(&bytes)
        .map(|file| {
            file.tabs
                .into_iter()
                .filter(|t| valid_target_id(&t.target_id))
                .take(MAX_TABS)
                .collect()
        })
        .unwrap_or_default()
}

/// 一時ファイルへ書いてから置き換える（ロック下でだけ呼ぶ）
fn write_tabs(dir: &Path, tabs: &[TabRecord]) -> Result<()> {
    let bytes = serde_json::to_vec(&json!({ "tabs": tabs }))
        .map_err(|_| BrowserError::Io("cannot encode the browser tab list".to_string()))?;
    let tmp = dir.join(format!("{SESSIONS_FILE}.{}.tmp", std::process::id()));
    // 以前の異常終了の残り。ロックを持っているので、他に書く者はいない
    let _ = std::fs::remove_file(&tmp);
    let mut file = new_private_file(&tmp).map_err(storage_error)?;
    file.write_all(&bytes)?;
    file.sync_all()?;
    drop(file);
    std::fs::rename(&tmp, dir.join(SESSIONS_FILE))?;
    Ok(())
}

/// プロファイル単位の排他ロック（手放す・プロセスが終わると解ける）
struct ProfileLock {
    _file: File,
}

impl ProfileLock {
    /// 取れるまで `wait` を上限に待つ。超えたら `Busy`
    fn acquire(dir: &Path, wait: Duration, cancel: &CancelSignal) -> Result<ProfileLock> {
        let file = open_lock_file(&dir.join(LOCK_FILE))?;
        let deadline = Instant::now() + wait;
        loop {
            match file.try_lock() {
                Ok(()) => return Ok(ProfileLock { _file: file }),
                Err(std::fs::TryLockError::WouldBlock) => {}
                Err(std::fs::TryLockError::Error(e)) => return Err(e.into()),
            }
            if Instant::now() >= deadline {
                return Err(BrowserError::Busy);
            }
            cancel.sleep(Duration::from_millis(50))?;
        }
    }
}

/// ロックファイルを開く（無ければ作る）。リンクは拒否する
fn open_lock_file(path: &Path) -> Result<File> {
    match std::fs::symlink_metadata(path) {
        Ok(meta) if !meta.is_file() || is_link(&meta) => {
            return Err(BrowserError::Io(
                "the browser profile lock is not a plain file".to_string(),
            ));
        }
        Ok(_) => {}
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => {}
        Err(e) => return Err(e.into()),
    }
    // リンクをたどらない開き方（storage::read_options）に、書込み・作成・本人限定の権限を足す。
    let mut options = crate::storage::read_options();
    options.write(true).create(true).truncate(false);
    #[cfg(unix)]
    {
        use std::os::unix::fs::OpenOptionsExt;
        options.mode(0o600);
    }
    Ok(options.open(path)?)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_tab_past_its_total_lifetime_is_not_live_even_before_its_expiry() {
        let dir = std::env::temp_dir().join(format!(
            "plumivox-host-test-{}",
            hex::encode(rand::random::<[u8; 8]>())
        ));
        std::fs::create_dir(&dir).unwrap();
        let tab = |target_id: &str, created_at| TabRecord {
            target_id: target_id.to_string(),
            pid: std::process::id(),
            expires_at: now_unix() + 60,
            created_at,
        };
        write_tabs(
            &dir,
            &[
                tab("old", now_unix() - MAX_KEPT_LIFETIME.as_secs() - 5),
                tab("recent", now_unix()),
                tab("unknown", 0),
            ],
        )
        .unwrap();
        let live = ["old", "recent", "unknown"].map(|id| is_own_live_tab(&dir, id));
        let _ = std::fs::remove_dir_all(&dir);
        assert_eq!(live, [false, true, true]);
    }
}
