//! Chrome を専用プロファイル + リモートデバッグで起動する（または既存に接続する）。
//!
//! - 起動引数は最小限（自動化フラグなし）。変える場合は実画面でログインを再検証すること
//! - ポートは `--remote-debugging-port=0` で Chrome に選ばせ、`DevToolsActivePort` を読んで `/json/version` で確かめてから接続する
//! - Chrome の標準出力・標準エラーは捨てる。Windows ではコンソール窓を出さない（`CREATE_NO_WINDOW`）
//! - 終了は CDP の `Browser.close` で正常終了させる（Cookie を確実に書き出すため）。応答しないときだけ、
//!   自分が起動したプロセスを止める。他プロセスが使用中の Chrome は道連れにしない
//! - ログイン用（`--login`）は、ポートも CDP も付けない普通の Chrome を開くだけ（[`launch_login_chrome`]）。X が
//!   リモートデバッグ付きの Chrome でのログインを受け付けないことがあるため。利用者が窓を閉じるまでプロセスの終了を待つ
//! - **プロファイルは絶対に削除しない**
//! - **起動前に `Local State` へ「OS パスワードは空ではない」を書く**（[`seed_local_state`]）。Windows アカウントのロック防止
//! - DevTools の確認（`/json/version`）は loopback への素の HTTP/1.1 で行う（HTTP クライアントのクレートは使わない）

use std::io::{Read, Write};
use std::net::{SocketAddr, TcpStream};
use std::path::{Path, PathBuf};
use std::process::{Child, Command, Stdio};
use std::time::{Duration, Instant, SystemTime};

use serde_json::{Value, json};

use super::BrowserError;
use super::cancel::CancelSignal;
use super::cdp::CdpClient;

type Result<T> = std::result::Result<T, BrowserError>;

/// 起動後に DevToolsActivePort が現れるまでの待ち上限
const DEVTOOLS_WAIT: Duration = Duration::from_secs(30);
/// `Browser.close` の後にプロセスが終わるまでの待ち上限。超えたら自分が起動したプロセスを止める
const EXIT_WAIT: Duration = Duration::from_secs(20);
/// 自分が起動していない Chrome を閉じた後、プロファイルの使用中の印が外れるまでの待ち上限
const PROFILE_RELEASE_WAIT: Duration = Duration::from_secs(20);
/// 起動時に、閉じかけの Chrome（ポートは応答せず、印だけ残っている）の終了を待つ上限
const PROFILE_SETTLE_WAIT: Duration = Duration::from_secs(5);

/// Chrome 起動オプション
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ChromeLaunchOptions {
    /// Chrome の実行ファイルのフルパス
    pub chrome_path: PathBuf,
    /// 専用プロファイル（`--user-data-dir`）。ログイン状態を保持するため使い回す。削除しない
    pub user_data_dir: PathBuf,
    /// ウィンドウを作らずに起動する（`--headless=new`）。ログインは利用者が画面で行うため、`--login` だけ false
    pub headless: bool,
}

/// 起動引数を組み立てる。
///
/// ログインを弾かれないよう最小限に保つ。
/// - `--enable-automation` などの自動化フラグは付けない（`navigator.webdriver` が true になりうる）
/// - 描画の間引き抑止フラグは付ける。ウィンドウが裏に回っても描画が止まらず、前面に出さなくてもクリックが応答する
/// - ウィンドウを表示する場合は画面内に普通に表示する（利用者がログイン操作をするため）
/// - `headless` のときだけ `--headless=new` と画面サイズを付ける
pub fn build_args(options: &ChromeLaunchOptions) -> Vec<String> {
    let mut args = vec![
        format!("--user-data-dir={}", options.user_data_dir.display()),
        "--remote-debugging-port=0".to_string(),
        "--no-first-run".to_string(),
        "--no-default-browser-check".to_string(),
        "--disable-backgrounding-occluded-windows".to_string(),
        "--disable-renderer-backgrounding".to_string(),
        "--disable-background-timer-throttling".to_string(),
        "--disable-features=CalculateNativeWinOcclusion".to_string(),
    ];
    if options.headless {
        args.push("--headless=new".to_string());
        args.push("--window-size=1280,900".to_string());
    }
    args.push("about:blank".to_string());
    args
}

/// ログイン用の普通の Chrome の起動引数。
///
/// X は自動操作用の接続（`--remote-debugging-port`・CDP）付きの Chrome でのログインを受け付けないことがあるため、
/// ポートも `--disable-*` も付けない。利用者の操作だけで使う（Plumivox は接続しない）。
pub fn build_login_args(user_data_dir: &Path, url: &str) -> Vec<String> {
    vec![
        format!("--user-data-dir={}", user_data_dir.display()),
        "--no-first-run".to_string(),
        "--no-default-browser-check".to_string(),
        url.to_string(),
    ]
}

/// 起動してからこの時間より前に終わり、かつプロファイルが他の Chrome に使われていれば、既に開いている窓へ処理を
/// 渡して終わった（引き渡し）とみなす
const HANDOFF_WINDOW: Duration = Duration::from_secs(5);

/// ログイン用に起動した普通の Chrome の終わり方
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum LoginEnd {
    /// 利用者が窓を閉じて、プロファイルの使用中の印も外れた（外れなかった場合も、待ち上限の後にこちらを返す）
    Closed,
    /// 別の Chrome がプロファイルを使っていて、起動したプロセスが既存の窓へ引き渡して終わった
    HandedOff,
}

/// ログイン用に起動した普通の Chrome（ポートなし・CDP なし）
pub struct LoginChrome {
    process: Child,
    user_data_dir: PathBuf,
    started: Instant,
}

/// ログイン用の普通の Chrome を起動する。プロファイルは削除しない。
pub fn launch_login_chrome(
    chrome_path: &Path,
    user_data_dir: &Path,
    url: &str,
) -> Result<LoginChrome> {
    std::fs::create_dir_all(user_data_dir)?;
    // 失敗しても起動は続ける（`launch_or_attach` と同じ）
    let _ = seed_local_state(user_data_dir);
    let mut command = Command::new(chrome_path);
    command
        .args(build_login_args(user_data_dir, url))
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null());
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        command.creation_flags(CREATE_NO_WINDOW);
    }
    // 別のプロセスグループにして、端末の Ctrl+C（SIGINT/SIGHUP）が Chrome へ届かないようにする
    #[cfg(unix)]
    {
        use std::os::unix::process::CommandExt;
        command.process_group(0);
    }
    let process = command
        .spawn()
        .map_err(|_| BrowserError::Unavailable("Chrome could not be started".to_string()))?;
    Ok(LoginChrome {
        process,
        user_data_dir: user_data_dir.to_path_buf(),
        started: Instant::now(),
    })
}

impl LoginChrome {
    /// 利用者が窓を閉じて Chrome のプロセスが終わるまで待つ（時間制限なし）。
    /// 取消（Ctrl+C）では待つのをやめて `Cancelled` を返し、Chrome は止めない（Cookie を失うため）
    pub fn wait_closed(&mut self, cancel: &CancelSignal) -> Result<LoginEnd> {
        self.wait_closed_releasing(cancel, &mut || {})
    }

    /// [`Self::wait_closed`] と同じ。加えて、使用中の印が付いたとき、またはプロセスが終わったときに、
    /// `release` を 1 回だけ呼ぶ（呼び出し側が起動の間だけ持つプロファイルのロックを手放す合図）。
    /// 印が付かないまま時間が過ぎても手放さない（起動が遅い Chrome に、ほかの操作が割り込まないように）。
    /// 引き渡し（`HandedOff`）は、早く正常終了（終了コード 0）したときだけ。異常終了は `Closed`
    pub fn wait_closed_releasing(
        &mut self,
        cancel: &CancelSignal,
        release: &mut dyn FnMut(),
    ) -> Result<LoginEnd> {
        let mut released = false;
        let mut release_once = |released: &mut bool| {
            if !*released {
                *released = true;
                release();
            }
        };
        let exited_cleanly = loop {
            cancel.check()?;
            if !released && profile_in_use(&self.user_data_dir) {
                release_once(&mut released);
            }
            match self.process.try_wait() {
                Ok(None) => cancel.sleep(Duration::from_millis(if released { 200 } else { 50 }))?,
                Ok(Some(status)) => break status.success(),
                Err(_) => break false,
            }
        };
        // 印の観測は、ロックを手放す前に取る（手放した直後に別の操作が起動した Chrome の印を、引き渡しと誤判定しない）
        let marked_by_another = profile_in_use(&self.user_data_dir);
        release_once(&mut released);
        if exited_cleanly && self.started.elapsed() < HANDOFF_WINDOW && marked_by_another {
            return Ok(LoginEnd::HandedOff);
        }
        // Cookie の書き出しを終えて印が外れるのを待つ（直後の画面なしの起動が ProfileInUse にならないように）
        wait_for_profile_free(&self.user_data_dir, PROFILE_RELEASE_WAIT);
        Ok(LoginEnd::Closed)
    }
}

/// `Local State` に書く `password_manager.os_password_last_changed`。int64 の上限近い値（Chromium の int64 pref は文字列で保存する）。
const OS_PASSWORD_LAST_CHANGED: &str = "9223372036854775000";

/// 起動前に user-data-dir の `Local State` へ「OS パスワードは確認済みで、空ではない」を書く。
/// Windows アカウントのロック防止。
///
/// 理由: Chromium は Windows で新しいプロファイルごとに「OS ユーザーのパスワードが空か」を確かめるため、
/// 空パスワードで LogonUser を呼ぶ。空でないアカウントではこれがログオン失敗として数えられ、失敗が重なると
/// アカウントがロックされる。`os_password_last_changed` に int64 上限近い値を入れておけば LogonUser は呼ばれない。
///
/// 保全:
/// - 既存の `Local State` の他のキーは保つ
/// - 既に同じ値なら書かない（Chrome が開いたままのプロファイルに触れない）
/// - 既存の `Local State` が JSON オブジェクトとして読めないときは触らない
/// - 一時ファイルへ書いてから置き換える
///
/// 書き込んだら true、変更不要・触らない場合は false。
pub fn seed_local_state(user_data_dir: &Path) -> std::io::Result<bool> {
    let path = user_data_dir.join("Local State");
    let mut root = match std::fs::read(&path) {
        Ok(bytes) => match serde_json::from_slice::<Value>(&bytes) {
            Ok(v @ Value::Object(_)) => v,
            _ => return Ok(false),
        },
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => Value::Object(Default::default()),
        Err(e) => return Err(e),
    };
    let Some(obj) = root.as_object_mut() else {
        return Ok(false);
    };
    let section = obj
        .entry("password_manager")
        .or_insert_with(|| Value::Object(Default::default()));
    let Some(section) = section.as_object_mut() else {
        return Ok(false);
    };
    let blank_ok = section.get("os_password_blank") == Some(&Value::Bool(false));
    let changed_ok = section
        .get("os_password_last_changed")
        .and_then(Value::as_str)
        == Some(OS_PASSWORD_LAST_CHANGED);
    if blank_ok && changed_ok {
        return Ok(false);
    }
    section.insert("os_password_blank".to_string(), Value::Bool(false));
    section.insert(
        "os_password_last_changed".to_string(),
        Value::String(OS_PASSWORD_LAST_CHANGED.to_string()),
    );
    let tmp = user_data_dir.join("Local State.plumivox-tmp");
    std::fs::write(&tmp, serde_json::to_vec(&root)?)?;
    std::fs::rename(&tmp, &path)?;
    Ok(true)
}

/// 起動済み（または既に起動していた）Chrome
pub struct ChromeInstance {
    process: Option<Child>,
    browser_ws_url: String,
    port: u16,
    user_data_dir: PathBuf,
    closed: bool,
}

#[cfg(unix)]
impl Drop for ChromeInstance {
    /// 閉じずに捨てられた、自分が起動した子プロセスが終わったときにゾンビにならないよう、別スレッドで刈り取る
    fn drop(&mut self) {
        if let Some(mut process) = self.process.take()
            && !matches!(process.try_wait(), Ok(Some(_)))
        {
            std::thread::spawn(move || {
                let _ = process.wait();
            });
        }
    }
}

impl ChromeInstance {
    /// ブラウザレベル CDP WebSocket エンドポイント
    pub fn browser_ws_url(&self) -> &str {
        &self.browser_ws_url
    }

    /// このプロセスが起動したか（false なら既に開いていた Chrome に接続しただけ）
    pub fn owned_by_tool(&self) -> bool {
        self.process.is_some()
    }

    /// `Browser.close` で正常終了させ、終わるのを待つ。
    ///
    /// 呼ぶかどうかの判断は呼び出し側（`host`）が行う（画面なしで、残りのタブが無いときだけ）。
    /// 時間内に終わらなければ、自分が起動したプロセスだけを止める。既に開いていた Chrome は止めない
    pub fn close(&mut self, client: Option<&CdpClient>) {
        if std::mem::replace(&mut self.closed, true) {
            return;
        }
        let exited = self
            .process
            .as_mut()
            .is_some_and(|p| matches!(p.try_wait(), Ok(Some(_))));
        if !exited && let Some(c) = client {
            // Browser.close は応答前に接続が切れることがある。終了待ちで判断する
            let _ = c.send("Browser.close", None, None, Duration::from_secs(10));
        }
        match self.process.as_mut() {
            Some(process) => {
                if !wait_for_exit(process, EXIT_WAIT) {
                    kill_process_tree(process);
                }
            }
            None => {
                wait_for_port_gone(self.port, Duration::from_secs(10));
                // DevTools を止めた後も、Chrome は Cookie の書き出しとプロファイルの終了を続け、最後に
                // lockfile / SingletonLock を手放す。直後の起動が ProfileInUse にならないよう、そこまで待つ
                wait_for_profile_free(&self.user_data_dir, PROFILE_RELEASE_WAIT);
            }
        }
    }
}

/// 専用プロファイルの Chrome に接続する。
/// そのプロファイルの Chrome がデバッグポート付きで既に開いていれば接続し、なければ新しく起動する。
///
/// デバッグポートなしで開かれていたら、起動せず `ProfileInUse` を返す（新しい chrome は既存の
/// ウィンドウへ処理を渡して終了するだけで、利用者のウィンドウに予期しないタブを開きかねないため）。
pub fn launch_or_attach(
    options: &ChromeLaunchOptions,
    cancel: &CancelSignal,
) -> Result<ChromeInstance> {
    std::fs::create_dir_all(&options.user_data_dir)?;
    let port_file = options.user_data_dir.join("DevToolsActivePort");

    let settle_deadline = Instant::now() + PROFILE_SETTLE_WAIT;
    loop {
        if let Some(chrome) = attach_instance(&options.user_data_dir) {
            return Ok(chrome);
        }
        if !profile_in_use(&options.user_data_dir) {
            break;
        }
        // ポートファイルが残っているのにポートが応答しない使用中は、終了処理中の Chrome かもしれない。少し待つ
        if !port_file.exists() || Instant::now() >= settle_deadline {
            return Err(BrowserError::ProfileInUse);
        }
        cancel.sleep(Duration::from_millis(100))?;
    }

    // 失敗しても起動は続ける（初回の確認が 1 回走るだけで、致命的ではない）
    let _ = seed_local_state(&options.user_data_dir);
    // 前回のポートファイルが残っていても読まないよう、起動時刻より新しいものだけを採る
    let launched_at = SystemTime::now() - Duration::from_secs(1);
    let mut command = Command::new(&options.chrome_path);
    command
        .args(build_args(options))
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null());
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        command.creation_flags(CREATE_NO_WINDOW);
    }
    let mut process = command
        .spawn()
        .map_err(|_| BrowserError::Unavailable("Chrome could not be started".to_string()))?;

    match wait_for_devtools(&port_file, launched_at, &mut process, cancel) {
        Ok((port, ws)) => Ok(ChromeInstance {
            process: Some(process),
            browser_ws_url: ws,
            port,
            user_data_dir: options.user_data_dir.clone(),
            closed: false,
        }),
        Err(e) => {
            // 起動に失敗したプロセスだけを止める。プロファイルは削除しない
            if !matches!(process.try_wait(), Ok(Some(_))) {
                kill_process_tree(&mut process);
            }
            Err(e)
        }
    }
}

#[cfg(windows)]
const CREATE_NO_WINDOW: u32 = 0x0800_0000;

/// 既にデバッグポート付きで開いている Chrome があれば、そのポートとブラウザの WebSocket URL を返す
pub fn attach_existing(user_data_dir: &Path) -> Option<(u16, String)> {
    let (port, ws_path) = try_read_port_file(&user_data_dir.join("DevToolsActivePort"))?;
    probe(port, &ws_path).map(|ws| (port, ws))
}

/// 既にデバッグポート付きで開いている Chrome があれば、起動せずに接続先を返す
pub fn attach_instance(user_data_dir: &Path) -> Option<ChromeInstance> {
    let (port, browser_ws_url) = attach_existing(user_data_dir)?;
    Some(ChromeInstance {
        process: None,
        browser_ws_url,
        port,
        user_data_dir: user_data_dir.to_path_buf(),
        closed: false,
    })
}

/// DevToolsActivePort（1 行目: ポート、2 行目: ws パス）を読む
fn try_read_port_file(port_file: &Path) -> Option<(u16, String)> {
    // Chrome 書き込み中の読み取り競合は None（呼び出し側で再試行する）
    let bytes = std::fs::read(port_file).ok()?;
    let text = String::from_utf8_lossy(&bytes);
    let mut lines = text.lines();
    let port: u16 = lines.next()?.trim().parse().ok()?;
    let path = lines.next()?.trim().to_string();
    (port > 0 && !path.is_empty()).then_some((port, path))
}

/// ポートが本当にこのプロファイルの Chrome の DevTools か確かめ、ブラウザの WebSocket URL を返す（違えば None）。
///
/// `expected_path` は DevToolsActivePort の 2 行目（`/devtools/browser/<id>`）。
/// 古いポートファイルの番号を別のプログラムが使っている場合に、誤って接続しないよう照合する。
pub fn probe(port: u16, expected_path: &str) -> Option<String> {
    let body = http_get_localhost(port, "/json/version", Duration::from_secs(3))?;
    let json: Value = serde_json::from_str(&body).ok()?;
    let url = json.get("webSocketDebuggerUrl")?.as_str()?;
    let parsed = url::Url::parse(url).ok()?;
    let ok = parsed.scheme() == "ws"
        && matches!(parsed.host_str(), Some("127.0.0.1" | "localhost"))
        && parsed.port() == Some(port)
        && parsed.path() == expected_path.trim();
    ok.then(|| url.to_string())
}

/// デバッグポートなしで、このプロファイルの Chrome が既に動いているか。
/// - Windows: Chrome が `lockfile` を共有なしの書き込みで開いている（共有違反になる）
/// - Unix: `SingletonLock` が指す pid が生きている
pub fn profile_in_use(user_data_dir: &Path) -> bool {
    #[cfg(windows)]
    {
        use std::os::windows::fs::OpenOptionsExt;
        const ERROR_SHARING_VIOLATION: i32 = 32;
        // FILE_SHARE_READ | FILE_SHARE_WRITE | FILE_SHARE_DELETE。ファイルは作らず、内容も変えない
        match std::fs::OpenOptions::new()
            .write(true)
            .share_mode(7)
            .open(user_data_dir.join("lockfile"))
        {
            Err(e) => e.raw_os_error() == Some(ERROR_SHARING_VIOLATION),
            Ok(_) => false,
        }
    }
    #[cfg(not(windows))]
    {
        // リンク先は "<ホスト名>-<pid>"
        std::fs::read_link(user_data_dir.join("SingletonLock"))
            .ok()
            .and_then(|t| {
                t.to_string_lossy()
                    .rsplit_once('-')
                    .and_then(|(_, pid)| pid.parse::<u32>().ok())
            })
            .is_some_and(process_alive)
    }
}

/// pid のプロセスが生きているか
pub fn process_alive(pid: u32) -> bool {
    #[cfg(windows)]
    {
        use windows_sys::Win32::Foundation::CloseHandle;
        use windows_sys::Win32::System::Threading::{
            GetExitCodeProcess, OpenProcess, PROCESS_QUERY_LIMITED_INFORMATION,
        };
        const STILL_ACTIVE: u32 = 259;
        // SAFETY: 取得したハンドルは必ず閉じる。コードの書き込み先は有効な u32
        unsafe {
            let handle = OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, 0, pid);
            if handle.is_null() {
                return false;
            }
            let mut code = 0u32;
            let ok = GetExitCodeProcess(handle, &mut code) != 0;
            CloseHandle(handle);
            ok && code == STILL_ACTIVE
        }
    }
    #[cfg(not(windows))]
    {
        // pid 0 は呼び出し元のプロセスグループ、負の値はグループ宛てになるため、生存扱いにしない
        if pid == 0 || pid > i32::MAX as u32 {
            return false;
        }
        // SAFETY: シグナル 0 は存在確認だけ
        let rc = unsafe { libc::kill(pid as i32, 0) };
        rc == 0 || std::io::Error::last_os_error().raw_os_error() == Some(libc::EPERM)
    }
}

/// loopback へ素の HTTP/1.1 GET を送り、200 の本文を返す（応答なし・別のプログラムなら None）
fn http_get_localhost(port: u16, path: &str, timeout: Duration) -> Option<String> {
    let addr = SocketAddr::from(([127, 0, 0, 1], port));
    let mut stream = TcpStream::connect_timeout(&addr, timeout).ok()?;
    stream.set_read_timeout(Some(timeout)).ok()?;
    stream.set_write_timeout(Some(timeout)).ok()?;
    let request = format!(
        "GET {path} HTTP/1.1\r\nHost: 127.0.0.1:{port}\r\nConnection: close\r\nAccept: application/json\r\n\r\n"
    );
    stream.write_all(request.as_bytes()).ok()?;

    let deadline = Instant::now() + timeout;
    let mut raw = Vec::new();
    let mut buf = [0u8; 8192];
    loop {
        match stream.read(&mut buf) {
            Ok(0) | Err(_) => break,
            Ok(n) => raw.extend_from_slice(&buf[..n]),
        }
        if Instant::now() > deadline || raw.len() > 1024 * 1024 {
            break;
        }
        // 本文の長さが分かっていて読み終えたら終わる（Connection: close を守らない相手への備え）
        if let Some((head, body)) = split_http(&raw)
            && let Some(len) = content_length(&head)
            && body.len() >= len
        {
            break;
        }
    }

    let (head, body) = split_http(&raw)?;
    let status_ok = head
        .lines()
        .next()
        .is_some_and(|l| l.split_whitespace().nth(1) == Some("200"));
    if !status_ok {
        return None;
    }
    let chunked = head.lines().any(|l| {
        let l = l.to_ascii_lowercase();
        l.starts_with("transfer-encoding:") && l.contains("chunked")
    });
    let body = if chunked {
        decode_chunked(&body)?
    } else {
        body
    };
    let body = match content_length(&head) {
        Some(len) if !chunked && body.len() > len => body[..len].to_vec(),
        _ => body,
    };
    String::from_utf8(body).ok()
}

fn split_http(raw: &[u8]) -> Option<(String, Vec<u8>)> {
    let pos = raw.windows(4).position(|w| w == b"\r\n\r\n")?;
    Some((
        String::from_utf8_lossy(&raw[..pos]).into_owned(),
        raw[pos + 4..].to_vec(),
    ))
}

fn content_length(head: &str) -> Option<usize> {
    head.lines().find_map(|l| {
        let (k, v) = l.split_once(':')?;
        k.trim()
            .eq_ignore_ascii_case("content-length")
            .then(|| v.trim().parse().ok())
            .flatten()
    })
}

fn decode_chunked(mut body: &[u8]) -> Option<Vec<u8>> {
    let mut out = Vec::new();
    loop {
        let line_end = body.windows(2).position(|w| w == b"\r\n")?;
        let size_text = std::str::from_utf8(&body[..line_end]).ok()?;
        let size = usize::from_str_radix(size_text.split(';').next()?.trim(), 16).ok()?;
        body = &body[line_end + 2..];
        if size == 0 {
            return Some(out);
        }
        if body.len() < size {
            return None;
        }
        out.extend_from_slice(&body[..size]);
        body = body.get(size + 2..)?;
    }
}

/// 起動後に書かれた DevToolsActivePort を待ち、接続先を確かめる
fn wait_for_devtools(
    port_file: &Path,
    launched_at: SystemTime,
    process: &mut Child,
    cancel: &CancelSignal,
) -> Result<(u16, String)> {
    let deadline = Instant::now() + DEVTOOLS_WAIT;
    while Instant::now() < deadline {
        cancel.check()?;
        let exited = matches!(process.try_wait(), Ok(Some(_)));
        let fresh = std::fs::metadata(port_file)
            .and_then(|m| m.modified())
            .is_ok_and(|t| t >= launched_at);
        if fresh
            && let Some((port, ws_path)) = try_read_port_file(port_file)
            && let Some(ws) = probe(port, &ws_path)
        {
            return Ok((port, ws));
        }
        if exited {
            return Err(BrowserError::Unavailable(
                "Chrome exited right after starting".to_string(),
            ));
        }
        cancel.sleep(Duration::from_millis(100))?;
    }
    Err(BrowserError::Timeout(
        "Chrome DevTools did not respond in time".to_string(),
    ))
}

/// プロセスの終了を待つ（時間内に終わったら true）
fn wait_for_exit(process: &mut Child, timeout: Duration) -> bool {
    let deadline = Instant::now() + timeout;
    loop {
        match process.try_wait() {
            Ok(None) => {}
            Ok(Some(_)) | Err(_) => return true,
        }
        if Instant::now() >= deadline {
            return false;
        }
        std::thread::sleep(Duration::from_millis(50));
    }
}

/// 自分が起動していない Chrome が終わるのを、デバッグポートが応答しなくなることで待つ
fn wait_for_port_gone(port: u16, timeout: Duration) {
    let deadline = Instant::now() + timeout;
    while Instant::now() < deadline {
        let addr = SocketAddr::from(([127, 0, 0, 1], port));
        if TcpStream::connect_timeout(&addr, Duration::from_millis(300)).is_err() {
            return;
        }
        std::thread::sleep(Duration::from_millis(100));
    }
}

/// プロファイルの使用中の印が外れるまで待つ（上限つき。外れなくても何もしない）
fn wait_for_profile_free(user_data_dir: &Path, timeout: Duration) {
    let deadline = Instant::now() + timeout;
    while profile_in_use(user_data_dir) && Instant::now() < deadline {
        std::thread::sleep(Duration::from_millis(100));
    }
}

/// 正常終了しなかった、自分が起動したプロセスだけを止める。プロファイルには触れない
fn kill_process_tree(process: &mut Child) {
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        // 子プロセスごと止める（taskkill は /T で木全体）。窓は出さない。PATH 検索に頼らずフルパスで起動する
        let system_root = crate::config::absolute_dir(std::env::var_os("SystemRoot"))
            .unwrap_or_else(|| "C:\\Windows".into());
        let taskkill = system_root.join("System32").join("taskkill.exe");
        let _ = Command::new(taskkill)
            .args(["/PID", &process.id().to_string(), "/T", "/F"])
            .stdin(Stdio::null())
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .creation_flags(CREATE_NO_WINDOW)
            .status();
    }
    let _ = process.kill();
    let _ = process.wait();
}

/// ヘッドレスの UA に含まれる "HeadlessChrome" を "Chrome" に置き換えた UA を返す。
/// ウィンドウ表示時など、置き換えが要らないときは None。
/// 置き換えは `Emulation.setUserAgentOverride` でページごとに適用する（[`headless_ua_override_params`]）
pub fn visible_user_agent(client: &CdpClient, cancel: &CancelSignal) -> Result<Option<String>> {
    let version = client.send_with_cancel(
        "Browser.getVersion",
        None,
        None,
        super::cdp::DEFAULT_TIMEOUT,
        Some(cancel),
    )?;
    Ok(version
        .get("userAgent")
        .and_then(Value::as_str)
        .filter(|ua| ua.contains("HeadlessChrome"))
        .map(|ua| ua.replace("HeadlessChrome", "Chrome")))
}

/// `Emulation.setUserAgentOverride` の引数
pub fn headless_ua_override_params(user_agent: &str) -> Value {
    json!({ "userAgent": user_agent })
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::net::TcpListener;

    /// 1 回だけ接続を受け、`response` をそのまま返す loopback の偽サーバー（ポートを返す）
    fn serve_once(response: &'static [u8]) -> u16 {
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let port = listener.local_addr().unwrap().port();
        std::thread::spawn(move || {
            let (mut stream, _) = listener.accept().unwrap();
            let mut buf = [0u8; 1024];
            let _ = stream.read(&mut buf);
            stream.write_all(response).unwrap();
        });
        port
    }

    /// 1 回だけ接続を受け、受けた要求（ヘッダーまで）を返す loopback の偽サーバー
    fn serve_capturing(response: &'static [u8]) -> (u16, std::sync::mpsc::Receiver<String>) {
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let port = listener.local_addr().unwrap().port();
        let (sent, received) = std::sync::mpsc::channel();
        std::thread::spawn(move || {
            let (mut stream, _) = listener.accept().unwrap();
            let mut buf = [0u8; 1024];
            let n = stream.read(&mut buf).unwrap_or(0);
            let _ = sent.send(String::from_utf8_lossy(&buf[..n]).into_owned());
            stream.write_all(response).unwrap();
        });
        (port, received)
    }

    fn get(response: &'static [u8]) -> Option<String> {
        http_get_localhost(
            serve_once(response),
            "/json/version",
            Duration::from_secs(3),
        )
    }

    mod http_get_localhost {
        use super::*;

        #[test]
        fn a_body_with_a_content_length() {
            assert_eq!(
                get(b"HTTP/1.1 200 OK\r\nContent-Length: 5\r\n\r\nhello"),
                Some("hello".to_string())
            );
        }

        #[test]
        fn bytes_after_the_content_length_are_dropped() {
            assert_eq!(
                get(b"HTTP/1.1 200 OK\r\nContent-Length: 5\r\n\r\nhello-extra"),
                Some("hello".to_string())
            );
        }

        #[test]
        fn a_content_length_header_in_any_case() {
            assert_eq!(
                get(b"HTTP/1.1 200 OK\r\ncontent-LENGTH: 2\r\n\r\nokay"),
                Some("ok".to_string())
            );
        }

        #[test]
        fn a_body_without_a_length_ends_when_the_server_closes() {
            assert_eq!(
                get(b"HTTP/1.1 200 OK\r\n\r\nuntil-close"),
                Some("until-close".to_string())
            );
        }

        #[test]
        fn a_chunked_body_with_a_chunk_extension() {
            assert_eq!(
                get(
                    b"HTTP/1.1 200 OK\r\nTransfer-Encoding: chunked\r\n\r\n3\r\nabc\r\n2;ext=1\r\nde\r\n0\r\n\r\n"
                ),
                Some("abcde".to_string())
            );
        }

        #[test]
        fn a_chunked_header_in_upper_case() {
            assert_eq!(
                get(b"HTTP/1.1 200 OK\r\nTRANSFER-ENCODING: Chunked\r\n\r\n2\r\nhi\r\n0\r\n\r\n"),
                Some("hi".to_string())
            );
        }

        #[test]
        fn a_chunk_size_in_upper_case_hex() {
            assert_eq!(
                get(
                    b"HTTP/1.1 200 OK\r\nTransfer-Encoding: chunked\r\n\r\nA\r\n0123456789\r\n0\r\n\r\n"
                ),
                Some("0123456789".to_string())
            );
        }

        #[test]
        fn a_chunked_body_cut_before_the_chunk_ends() {
            assert_eq!(
                get(b"HTTP/1.1 200 OK\r\nTransfer-Encoding: chunked\r\n\r\n9\r\nabc"),
                None
            );
        }

        #[test]
        fn a_chunk_size_that_is_not_hex() {
            assert_eq!(
                get(b"HTTP/1.1 200 OK\r\nTransfer-Encoding: chunked\r\n\r\nzz\r\nab\r\n0\r\n\r\n"),
                None
            );
        }

        #[test]
        fn a_non_200_status() {
            assert_eq!(
                get(b"HTTP/1.1 404 Not Found\r\nContent-Length: 2\r\n\r\nno"),
                None
            );
        }

        #[test]
        fn a_status_line_with_no_code() {
            assert_eq!(get(b"HTTP/1.1\r\nContent-Length: 2\r\n\r\nno"), None);
        }

        #[test]
        fn a_reply_that_is_not_http() {
            assert_eq!(get(b"hello there"), None);
        }

        #[test]
        fn a_reply_with_no_end_of_headers() {
            assert_eq!(get(b"HTTP/1.1 200 OK\r\nContent-Length: 2\r\n"), None);
        }

        #[test]
        fn a_body_that_is_not_utf8() {
            assert_eq!(
                get(b"HTTP/1.1 200 OK\r\nContent-Length: 2\r\n\r\n\xff\xfe"),
                None
            );
        }

        #[test]
        fn an_empty_body() {
            assert_eq!(
                get(b"HTTP/1.1 200 OK\r\nContent-Length: 0\r\n\r\n"),
                Some(String::new())
            );
        }

        #[test]
        fn a_port_where_nothing_listens() {
            let port = {
                let listener = TcpListener::bind("127.0.0.1:0").unwrap();
                listener.local_addr().unwrap().port()
            };
            assert_eq!(
                http_get_localhost(port, "/json/version", Duration::from_millis(500)),
                None
            );
        }

        #[test]
        fn the_request_names_the_path_the_loopback_host_and_closes_the_connection() {
            let (port, received) =
                serve_capturing(b"HTTP/1.1 200 OK\r\nContent-Length: 1\r\n\r\nx");
            http_get_localhost(port, "/json/version", Duration::from_secs(3));
            assert_eq!(
                received.recv().unwrap(),
                format!(
                    "GET /json/version HTTP/1.1\r\nHost: 127.0.0.1:{port}\r\nConnection: close\r\nAccept: application/json\r\n\r\n"
                )
            );
        }
    }
}
