//! 偽 Chrome（`tests/fake-chrome.rs`）の場所・出力先・記録を整える補助。
//!
//! 環境変数（試験用ビルドだけが読む）:
//! - `PLUMIVOX_BROWSER_TEST_CHROME`: 偽 Chrome の実行ファイル。[`init`] が設定する
//! - `PLUMIVOX_BROWSER_E2E_OUTPUT_DIR`: 指定があれば、記録を `<その下>/<プロファイルのフォルダー名>/cdp-trace.json` に置く。
//!   未指定なら記録は `<user-data-dir>/cdp-trace.json`
//! - `PLUMIVOX_FAKE_CHROME_SCENARIO`（偽 Chrome の場面）・`PLUMIVOX_FAKE_CHROME_MAX_SECONDS`（取り残し防止、既定 120 秒）

// 統合テストごとに使う補助が違うため、使われない関数の警告は出さない。
#![allow(dead_code)]

use std::path::{Path, PathBuf};
use std::process::{Child, Command, Stdio};
use std::sync::Once;

use serde_json::Value;

pub const OUTPUT_ENV: &str = "PLUMIVOX_BROWSER_E2E_OUTPUT_DIR";

/// 偽 Chrome を `chrome::find_chrome` が見つけられるようにする（プロセスで1回）
pub fn init() {
    static ONCE: Once = Once::new();
    ONCE.call_once(|| {
        // SAFETY: 他のスレッドが環境変数を読む前（各テストの最初）に、1回だけ設定する
        unsafe {
            // 開発者の環境の状態ルートを、試験（プロセス内の BrowserHost）にも子プロセスにも引き継がない
            std::env::remove_var("PLUMIVOX_STATE_DIR");
            std::env::set_var(
                "PLUMIVOX_BROWSER_TEST_CHROME",
                env!("CARGO_BIN_EXE_plumivox-fake-chrome"),
            );
        }
    });
}

/// テストごとの状態ルート。手放すと片付ける
pub struct TempState {
    path: PathBuf,
}

impl TempState {
    pub fn new() -> TempState {
        init();
        let id = hex::encode(rand::random::<[u8; 8]>());
        let path = std::env::temp_dir().join(format!("plumivox-browser-test-{id}"));
        std::fs::create_dir_all(&path).expect("create the test state directory");
        TempState { path }
    }

    pub fn path(&self) -> PathBuf {
        self.path.clone()
    }
}

/// `DevToolsActivePort` の1行目のポートが、接続を受け付けるか
fn port_answers(file: &Path) -> bool {
    let Some(port) = std::fs::read_to_string(file).ok().and_then(|text| {
        text.lines()
            .next()
            .and_then(|l| l.trim().parse::<u16>().ok())
    }) else {
        return false;
    };
    let address = std::net::SocketAddr::from(([127, 0, 0, 1], port));
    std::net::TcpStream::connect_timeout(&address, std::time::Duration::from_millis(300)).is_ok()
}

/// 状態ルートの下（深さ3まで）で、まだ動いている偽 Chrome の `DevToolsActivePort`（終わるときに消える）
fn running_fakes(root: &Path, depth: u32) -> Vec<PathBuf> {
    let mut found = Vec::new();
    let Ok(entries) = std::fs::read_dir(root) else {
        return found;
    };
    for entry in entries.flatten() {
        let path = entry.path();
        if path.file_name().is_some_and(|n| n == "DevToolsActivePort") {
            // 強制終了された偽 Chrome はファイルを残すので、ポートが応答するものだけを動いているとみなす
            if port_answers(&path) {
                found.push(path);
            }
        } else if depth > 0 && entry.file_type().is_ok_and(|t| t.is_dir()) {
            found.extend(running_fakes(&path, depth - 1));
        }
    }
    found
}

impl Drop for TempState {
    /// 偽 Chrome が終わるのを待ってから片付ける。上限まで待っても動いているものがあれば、タブを閉じ忘れた
    /// 取り残しなので、試験の失敗にする（片付けは先に済ませる）
    fn drop(&mut self) {
        let deadline = std::time::Instant::now() + std::time::Duration::from_secs(15);
        let mut stray = running_fakes(&self.path, 3);
        while !stray.is_empty() && std::time::Instant::now() < deadline {
            std::thread::sleep(std::time::Duration::from_millis(100));
            stray = running_fakes(&self.path, 3);
        }
        // 終わった直後は、プロファイルの印がまだ外れていないことがあるので、少し待ち直す
        for _ in 0..10 {
            if std::fs::remove_dir_all(&self.path).is_ok() {
                break;
            }
            std::thread::sleep(std::time::Duration::from_millis(200));
        }
        if !stray.is_empty() && !std::thread::panicking() {
            panic!(
                "a fake Chrome was left running after the test (a tab was not closed): {} profile(s)",
                stray.len()
            );
        }
    }
}

/// 記録（`cdp-trace.json`）を読む。無ければ空
pub fn read_trace(user_data_dir: &Path) -> Vec<Value> {
    let path = match std::env::var_os(OUTPUT_ENV).filter(|v| !v.is_empty()) {
        Some(root) => PathBuf::from(root)
            .join(user_data_dir.file_name().unwrap_or_default())
            .join("cdp-trace.json"),
        None => user_data_dir.join("cdp-trace.json"),
    };
    std::fs::read(path)
        .ok()
        .and_then(|b| serde_json::from_slice(&b).ok())
        .unwrap_or_default()
}

/// 受けた CDP メソッドの並び
pub fn methods(trace: &[Value]) -> Vec<String> {
    trace
        .iter()
        .filter_map(|e| e["method"].as_str().map(str::to_string))
        .collect()
}

/// 指定メソッドの記録（params つき）
pub fn calls<'a>(trace: &'a [Value], method: &str) -> Vec<&'a Value> {
    trace
        .iter()
        .filter(|e| e["method"].as_str() == Some(method))
        .collect()
}

/// 偽 Chrome を起動した回数
pub fn launches(trace: &[Value]) -> usize {
    trace
        .iter()
        .filter(|e| e["event"].as_str() == Some("launch"))
        .count()
}

/// `link` から `target`（フォルダー）へのリンクを作る。Windows はジャンクション、Unix はシンボリックリンク。
/// 作れなければ false（呼び出し側は試験を省く）
pub fn make_dir_link(link: &Path, target: &Path) -> bool {
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        let shell = std::env::var_os("ComSpec").unwrap_or_else(|| "cmd.exe".into());
        Command::new(shell)
            .args(["/d", "/c", "mklink", "/J"])
            .arg(link)
            .arg(target)
            .stdin(Stdio::null())
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .creation_flags(0x0800_0000)
            .status()
            .is_ok_and(|s| s.success())
    }
    #[cfg(unix)]
    {
        std::os::unix::fs::symlink(target, link).is_ok()
    }
}

/// リンク自体だけを外す（リンク先は消さない）
pub fn remove_dir_link(link: &Path) {
    #[cfg(windows)]
    let _ = std::fs::remove_dir(link);
    #[cfg(unix)]
    let _ = std::fs::remove_file(link);
}

/// 既に終わったプロセスの pid（消えた pid の見本）
pub fn dead_pid() -> u32 {
    let mut command = Command::new(env!("CARGO_BIN_EXE_plumivox-fake-chrome"));
    // --user-data-dir が無いと偽 Chrome はすぐ終わる
    command
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null());
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        command.creation_flags(0x0800_0000);
    }
    let mut child = command.spawn().expect("spawn the fake Chrome");
    let pid = child.id();
    let _ = child.wait();
    pid
}

/// 偽 Chrome を直接起動する（場面つき）。窓は出さない
pub fn spawn(user_data_dir: &Path, scenario: &str) -> Child {
    spawn_with(user_data_dir, scenario, true)
}

/// 偽 Chrome を直接起動する。`headless` が false なら画面あり（`--headless` なし）
pub fn spawn_with(user_data_dir: &Path, scenario: &str, headless: bool) -> Child {
    let mut command = Command::new(env!("CARGO_BIN_EXE_plumivox-fake-chrome"));
    command
        .arg(format!("--user-data-dir={}", user_data_dir.display()))
        .arg("--remote-debugging-port=0")
        .env_remove("PLUMIVOX_STATE_DIR")
        .env("PLUMIVOX_FAKE_CHROME_SCENARIO", scenario)
        .env("PLUMIVOX_FAKE_CHROME_MAX_SECONDS", "60")
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null());
    if headless {
        command.arg("--headless=new");
    }
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        command.creation_flags(0x0800_0000);
    }
    command.spawn().expect("spawn the fake Chrome")
}
