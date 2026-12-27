//! Chrome の起動・接続・排他・閉じる判断を、偽 Chrome（`plumivox-fake-chrome`）で確かめる。本物の Chrome は使わない。
//! - 起動して接続でき、既に起動中なら接続を再利用する
//! - 同じプロファイルの操作は排他で、待ち上限を超えたら BROWSER_BUSY
//! - 残りのタブが無いときだけ Chrome を閉じ、期限切れのタブは次の操作が片付ける
//! - デバッグポートなしで同じプロファイルが開いていたら BROWSER_PROFILE_IN_USE
//! - ログイン用（`--login`）の口は、ポートなしの普通の Chrome を開いてロックを保ち、窓が閉じるまで待つ

#[path = "support/fake_chrome.rs"]
mod fake_chrome;
#[path = "support/kill.rs"]
mod kill;

use std::sync::mpsc;
use std::time::{Duration, Instant};

use plumivox::browser::BrowserError;
use plumivox::browser::cancel::CancelSignal;
use plumivox::browser::cdp::CdpClient;
use plumivox::browser::chrome::find_chrome;
use plumivox::browser::host::{BrowserHost, Purpose, profile_key};
use plumivox::browser::launcher::{
    ChromeLaunchOptions, LoginEnd, attach_existing, launch_login_chrome, launch_or_attach,
    profile_in_use,
};
use serde_json::{Value, json};

use fake_chrome::{
    TempState, calls, dead_pid, launches, make_dir_link, methods, read_trace, remove_dir_link,
    spawn, spawn_with,
};

fn never() -> CancelSignal {
    CancelSignal::never()
}

fn wait_for(what: &str, mut condition: impl FnMut() -> bool) {
    let deadline = Instant::now() + Duration::from_secs(10);
    while !condition() {
        assert!(Instant::now() < deadline, "timed out waiting for {what}");
        std::thread::sleep(Duration::from_millis(25));
    }
}

fn sessions_tabs(dir: &std::path::Path) -> Vec<Value> {
    let bytes = std::fs::read(dir.join("sessions.json")).expect("sessions.json");
    let file: Value = serde_json::from_slice(&bytes).expect("valid JSON");
    file["tabs"].as_array().expect("tabs").clone()
}

#[test]
fn launches_then_reuses_the_running_chrome() {
    let state = TempState::new();
    let host = BrowserHost::new(Some(state.path()));
    let dir = host.profile_dir("Alice").unwrap();
    let options = ChromeLaunchOptions {
        chrome_path: find_chrome().unwrap(),
        user_data_dir: dir.clone(),
        headless: true,
    };

    let mut first = launch_or_attach(&options, &never()).unwrap();
    assert!(first.owned_by_tool());
    let second = launch_or_attach(&options, &never()).unwrap();
    assert!(!second.owned_by_tool());
    assert_eq!(first.browser_ws_url(), second.browser_ws_url());

    let client = CdpClient::connect(first.browser_ws_url()).unwrap();
    first.close(Some(&client));
    client.close();

    let trace = read_trace(&dir);
    assert_eq!(launches(&trace), 1);
    assert_eq!(calls(&trace, "Browser.close").len(), 1);
    assert!(!dir.join("DevToolsActivePort").exists());
}

#[test]
fn an_operation_uses_its_own_tab_and_closes_chrome_when_nothing_remains() {
    let state = TempState::new();
    let host = BrowserHost::new(Some(state.path()));
    // ユーザー名の大文字小文字は同じプロファイル
    assert_eq!(profile_key("Alice"), profile_key("alice"));
    let dir = host.profile_dir("Alice").unwrap();

    let tab = host
        .with_page("Alice", Purpose::Read, &never(), |page| {
            Ok(page.target_id().to_string())
        })
        .unwrap();

    let trace = read_trace(&dir);
    let order = methods(&trace);
    let position = |name: &str| order.iter().position(|m| m == name).unwrap();
    assert!(position("Target.createTarget") < position("Target.attachToTarget"));
    assert!(position("Target.attachToTarget") < position("Emulation.setUserAgentOverride"));
    assert!(position("Emulation.setUserAgentOverride") < position("Target.closeTarget"));
    assert!(position("Target.closeTarget") < position("Browser.close"));
    // 画面なしの UA の "HeadlessChrome" は "Chrome" に置き換わる
    let ua = calls(&trace, "Emulation.setUserAgentOverride")[0]["params"]["userAgent"]
        .as_str()
        .unwrap()
        .to_string();
    assert!(ua.contains("Chrome/") && !ua.contains("HeadlessChrome"));
    // 閉じたのは自分のタブ
    assert_eq!(
        calls(&trace, "Target.closeTarget")[0]["params"]["targetId"],
        tab
    );
    assert!(sessions_tabs(&dir).is_empty());
    assert!(!dir.join("DevToolsActivePort").exists());
    // プロファイルの権限と、ロックのファイルの置き場
    assert!(dir.join("plumivox-profile.lock").is_file());
}

#[test]
fn a_second_operation_gets_busy_after_the_wait_limit() {
    let state = TempState::new();
    let host = BrowserHost::new(Some(state.path())).with_lock_wait(Duration::from_millis(300));
    let dir = host.profile_dir("alice").unwrap();

    let (started_tx, started_rx) = mpsc::channel();
    let holder = {
        let host = host.clone();
        std::thread::spawn(move || {
            host.with_page("alice", Purpose::Post, &never(), |_| {
                started_tx.send(()).unwrap();
                std::thread::sleep(Duration::from_millis(1500));
                Ok(())
            })
        })
    };
    started_rx.recv().unwrap();

    let began = Instant::now();
    let error = host
        .with_page("ALICE", Purpose::Read, &never(), |_| Ok(()))
        .unwrap_err();
    assert_eq!(error, BrowserError::Busy);
    assert!(began.elapsed() < Duration::from_millis(1400));
    holder.join().unwrap().unwrap();

    // 待たされた操作は Chrome へ何も送っていない。ロックが解けた後は通る
    assert_eq!(calls(&read_trace(&dir), "Target.createTarget").len(), 1);
    host.with_page("alice", Purpose::Read, &never(), |_| Ok(()))
        .unwrap();
    assert_eq!(calls(&read_trace(&dir), "Target.createTarget").len(), 2);
}

#[test]
fn a_remaining_tab_keeps_chrome_open_until_it_expires() {
    let state = TempState::new();
    let host = BrowserHost::new(Some(state.path()));
    let dir = host.profile_dir("alice").unwrap();

    let kept = host
        .with_page_kept("alice", Purpose::Read, &never(), |page| {
            // 期限は UNIX 秒の切り捨てなので、並列の負荷でも切れないよう余裕を持たせる
            Ok((page.target_id().to_string(), Some(Duration::from_secs(3))))
        })
        .unwrap();
    let trace = read_trace(&dir);
    assert!(calls(&trace, "Browser.close").is_empty());
    assert!(dir.join("DevToolsActivePort").exists());
    let tabs = sessions_tabs(&dir);
    assert_eq!(tabs.len(), 1);
    assert_eq!(tabs[0]["targetId"], kept);
    assert_eq!(tabs[0]["pid"], std::process::id());

    // 期限内の別の操作は、起動中の Chrome に接続し、残したタブにも Chrome にも触れない
    host.with_page("alice", Purpose::Read, &never(), |_| Ok(()))
        .unwrap();
    let trace = read_trace(&dir);
    assert_eq!(launches(&trace), 1);
    assert!(calls(&trace, "Browser.close").is_empty());
    assert!(
        calls(&trace, "Target.closeTarget")
            .iter()
            .all(|c| c["params"]["targetId"] != kept)
    );

    // 期限が切れた後の操作が、そのタブを閉じ、残りが無くなった Chrome を閉じる
    std::thread::sleep(Duration::from_millis(4200));
    host.with_page("alice", Purpose::Read, &never(), |_| Ok(()))
        .unwrap();
    let trace = read_trace(&dir);
    assert_eq!(launches(&trace), 1);
    assert!(
        calls(&trace, "Target.closeTarget")
            .iter()
            .any(|c| c["params"]["targetId"] == kept)
    );
    assert_eq!(calls(&trace, "Browser.close").len(), 1);
    assert!(sessions_tabs(&dir).is_empty());
}

#[test]
fn a_profile_open_without_a_debug_port_is_reported_and_left_alone() {
    let state = TempState::new();
    let host = BrowserHost::new(Some(state.path()));
    let dir = host.profile_dir("alice").unwrap();
    let mut other = fake_chrome::spawn(&dir, "no-debug-port");
    wait_for("the profile in-use mark", || profile_in_use(&dir));

    let error = host
        .with_page("alice", Purpose::Read, &never(), |_| Ok(()))
        .unwrap_err();
    assert_eq!(error, BrowserError::ProfileInUse);
    // 新しい Chrome を起動していない（開いている窓へ処理を渡さない）
    assert_eq!(launches(&read_trace(&dir)), 1);

    let _ = other.kill();
    let _ = other.wait();
}

const LOGIN_URL: &str = "https://x.com/i/flow/login";

#[test]
fn the_login_window_is_a_plain_chrome_that_refuses_other_operations_until_it_is_closed() {
    let state = TempState::new();
    let host = BrowserHost::new(Some(state.path())).with_lock_wait(Duration::from_millis(200));
    let dir = host.profile_dir("alice").unwrap();
    std::fs::write(dir.join("fake-scenario.txt"), "plain-exit=1500").unwrap();

    let window = host
        .open_login_window("alice", LOGIN_URL, &never())
        .unwrap();
    wait_for("the launch record", || !read_trace(&dir).is_empty());
    let trace = read_trace(&dir);
    // ポートなし・自動操作用のフラグなしで、ログインの入口だけを開く
    assert_eq!(trace[0]["debugPort"], false);
    assert_eq!(trace[0]["url"], LOGIN_URL);
    assert_eq!(
        trace[0]["flags"],
        json!([
            "--user-data-dir",
            "--no-first-run",
            "--no-default-browser-check"
        ])
    );
    // 待ちの中で、印が付いたときにロックを手放す。その後のほかの操作は、BROWSER_BUSY ではなく BROWSER_PROFILE_IN_USE になる
    let began = Instant::now();
    let waiter = std::thread::spawn(move || window.wait_closed(&never()));
    wait_for("the profile in-use mark", || profile_in_use(&dir));
    let began_other = Instant::now();
    let error = host
        .with_page("alice", Purpose::Read, &never(), |_| Ok(()))
        .unwrap_err();
    assert_eq!(error, BrowserError::ProfileInUse);
    assert!(began_other.elapsed() < Duration::from_secs(4));

    // 窓が閉じる（プロセスが終わる）まで待ち、その後は印もロックも外れている
    assert_eq!(waiter.join().unwrap().unwrap(), LoginEnd::Closed);
    assert!(began.elapsed() >= Duration::from_millis(500));
    assert!(!profile_in_use(&dir));
    assert!(methods(&read_trace(&dir)).is_empty());
    host.with_page("alice", Purpose::Read, &never(), |_| Ok(()))
        .unwrap();
}

#[test]
fn a_slow_starting_login_chrome_keeps_the_lock_until_it_marks_the_profile() {
    let state = TempState::new();
    let host = BrowserHost::new(Some(state.path())).with_lock_wait(Duration::from_millis(200));
    let dir = host.profile_dir("alice").unwrap();
    // 使用中の印が、引き渡し判定の時間（5 秒）より後に付く
    std::fs::write(
        dir.join("fake-scenario.txt"),
        "slow-mark=7000,plain-exit=500",
    )
    .unwrap();

    let began = Instant::now();
    let window = host
        .open_login_window("alice", LOGIN_URL, &never())
        .unwrap();
    let waiter = std::thread::spawn(move || window.wait_closed(&never()));
    // 印が付く前は、ほかの操作はロック待ちになる（同じプロファイルで画面なしの Chrome を起動しない）
    for at in [Duration::from_millis(300), Duration::from_millis(5500)] {
        std::thread::sleep(at.saturating_sub(began.elapsed()));
        assert!(!profile_in_use(&dir), "the mark came too early");
        let error = host
            .with_page("alice", Purpose::Read, &never(), |_| Ok(()))
            .unwrap_err();
        assert_eq!(error, BrowserError::Busy);
    }
    assert_eq!(waiter.join().unwrap().unwrap(), LoginEnd::Closed);
    // 起動した Chrome は 1 つだけ（普通の Chrome）
    assert_eq!(launches(&read_trace(&dir)), 1);
    host.with_page("alice", Purpose::Read, &never(), |_| Ok(()))
        .unwrap();
}

#[test]
fn cancelling_the_wait_leaves_the_login_window_open() {
    let state = TempState::new();
    let host = BrowserHost::new(Some(state.path()));
    let dir = host.profile_dir("alice").unwrap();
    std::fs::write(dir.join("fake-scenario.txt"), "plain-exit=3000").unwrap();

    let window = host
        .open_login_window("alice", LOGIN_URL, &never())
        .unwrap();
    wait_for("the profile in-use mark", || profile_in_use(&dir));
    let token = tokio_util::sync::CancellationToken::new();
    let canceller = token.clone();
    std::thread::spawn(move || {
        std::thread::sleep(Duration::from_millis(300));
        canceller.cancel();
    });
    let error = window.wait_closed(&CancelSignal::new(token)).unwrap_err();
    assert_eq!(error, BrowserError::Cancelled);
    // Chrome は止めていない（偽 Chrome は自分で終わる）
    assert!(profile_in_use(&dir));
    wait_for("the fake Chrome to end by itself", || !profile_in_use(&dir));
}

#[test]
fn a_background_login_window_returns_while_the_window_is_open_and_refuses_other_operations() {
    let state = TempState::new();
    let host = BrowserHost::new(Some(state.path())).with_lock_wait(Duration::from_millis(200));
    let dir = host.profile_dir("alice").unwrap();
    std::fs::write(dir.join("fake-scenario.txt"), "plain-exit=6000").unwrap();

    host.open_login_window_in_background("alice", LOGIN_URL, &never())
        .unwrap();
    // 窓はまだ開いている（閉じるのを待たずに返した）。ロックは手放していて、ほかの操作は ProfileInUse
    assert!(profile_in_use(&dir));
    let error = host
        .with_page("alice", Purpose::Read, &never(), |_| Ok(()))
        .unwrap_err();
    assert_eq!(error, BrowserError::ProfileInUse);
    // 2回目の窓も開かない
    let error = host
        .open_login_window_in_background("alice", LOGIN_URL, &never())
        .unwrap_err();
    assert_eq!(error, BrowserError::ProfileInUse);
    let trace = read_trace(&dir);
    assert_eq!(launches(&trace), 1);
    assert_eq!(trace[0]["debugPort"], false);
    assert_eq!(trace[0]["url"], LOGIN_URL);
    assert!(methods(&trace).is_empty());
    // 窓が閉じた後は、普通に使える
    wait_for("the fake Chrome to end by itself", || !profile_in_use(&dir));
    host.with_page("alice", Purpose::Read, &never(), |_| Ok(()))
        .unwrap();
}

#[test]
fn a_slow_starting_background_login_window_keeps_the_lock_until_it_marks_the_profile() {
    let state = TempState::new();
    let host = BrowserHost::new(Some(state.path())).with_lock_wait(Duration::from_millis(200));
    let dir = host.profile_dir("alice").unwrap();
    std::fs::write(
        dir.join("fake-scenario.txt"),
        "slow-mark=7000,plain-exit=3000",
    )
    .unwrap();

    // 印が付く前に返さない（待ち上限の範囲内）。返った後は、印が付いていて窓が開いている
    host.open_login_window_in_background("alice", LOGIN_URL, &never())
        .unwrap();
    assert!(profile_in_use(&dir));
    assert_eq!(launches(&read_trace(&dir)), 1);
    wait_for("the fake Chrome to end by itself", || !profile_in_use(&dir));
}

#[test]
fn a_background_login_window_that_hands_over_to_another_chrome_fails() {
    let state = TempState::new();
    let host = BrowserHost::new(Some(state.path()));
    let dir = host.profile_dir("alice").unwrap();
    std::fs::write(dir.join("fake-scenario.txt"), "handoff").unwrap();

    let error = host
        .open_login_window_in_background("alice", LOGIN_URL, &never())
        .unwrap_err();
    assert_eq!(error, BrowserError::ProfileInUse);
    // 起動の記録を残すのは、先に使っていた別の偽 Chrome だけ
    let trace = read_trace(&dir);
    assert_eq!(launches(&trace), 1);
    let holder = trace.iter().find(|e| e["event"] == "launch").unwrap();
    kill::kill_pid(holder["pid"].as_u64().unwrap() as u32);
    wait_for("the other fake Chrome to end", || !profile_in_use(&dir));
}

#[test]
fn a_background_login_window_that_closes_right_away_fails() {
    let state = TempState::new();
    let host = BrowserHost::new(Some(state.path()));
    let dir = host.profile_dir("alice").unwrap();
    std::fs::write(dir.join("fake-scenario.txt"), "plain-exit=200").unwrap();

    let error = host
        .open_login_window_in_background("alice", LOGIN_URL, &never())
        .unwrap_err();
    assert!(matches!(error, BrowserError::Unavailable(_)), "{error:?}");
    assert!(!profile_in_use(&dir));
}

#[test]
fn a_login_window_that_hands_over_to_another_chrome_is_reported() {
    let state = TempState::new();
    let host = BrowserHost::new(Some(state.path()));
    let dir = host.profile_dir("alice").unwrap();
    let other = spawn(&dir, "no-debug-port");
    wait_for("the profile in-use mark", || profile_in_use(&dir));

    // 起動した Chrome は、使用中の印を見て何もせず終わる（既存の窓へ引き渡された）
    let mut chrome = launch_login_chrome(&find_chrome().unwrap(), &dir, LOGIN_URL).expect("launch");
    assert_eq!(chrome.wait_closed(&never()).unwrap(), LoginEnd::HandedOff);
    kill(other);
}

#[test]
fn the_login_window_refuses_a_profile_used_by_an_uncontrollable_chrome() {
    let state = TempState::new();
    let host = BrowserHost::new(Some(state.path()));
    let dir = host.profile_dir("alice").unwrap();
    let other = spawn_with(&dir, "", false);
    wait_for("the debug port", || attach_existing(&dir).is_some());

    let error = host
        .open_login_window("alice", LOGIN_URL, &never())
        .err()
        .expect("must not open");
    assert_eq!(error, BrowserError::ProfileInUse);
    // 開いていた Chrome には触れず、新しい Chrome も起動していない
    assert!(calls(&read_trace(&dir), "Browser.close").is_empty());
    assert_eq!(launches(&read_trace(&dir)), 1);
    kill(other);
}

fn options(dir: &std::path::Path, headless: bool) -> ChromeLaunchOptions {
    ChromeLaunchOptions {
        chrome_path: find_chrome().unwrap(),
        user_data_dir: dir.to_path_buf(),
        headless,
    }
}

fn now_secs() -> u64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .unwrap()
        .as_secs()
}

fn kill(mut child: std::process::Child) {
    let _ = child.kill();
    let _ = child.wait();
}

#[test]
fn closing_a_chrome_we_did_not_start_waits_for_a_late_profile_release() {
    let state = TempState::new();
    let host = BrowserHost::new(Some(state.path()));
    let dir = host.profile_dir("alice").unwrap();
    // ポートを閉じた後、1.5 秒たってから印を外す Chrome
    let other = spawn(&dir, "slow-release=1500");
    wait_for("the debug port", || attach_existing(&dir).is_some());

    let mut attached = launch_or_attach(&options(&dir, true), &never()).unwrap();
    assert!(!attached.owned_by_tool());
    let client = CdpClient::connect(attached.browser_ws_url()).unwrap();
    let began = Instant::now();
    attached.close(Some(&client));
    // 印が外れるまで待って戻る
    assert!(began.elapsed() >= Duration::from_millis(1200));
    assert!(!profile_in_use(&dir));
    client.close();

    // 直後の起動は ProfileInUse にならない
    let mut next = launch_or_attach(&options(&dir, true), &never()).unwrap();
    assert!(next.owned_by_tool());
    let client = CdpClient::connect(next.browser_ws_url()).unwrap();
    next.close(Some(&client));
    client.close();
    assert_eq!(launches(&read_trace(&dir)), 2);
    kill(other);
}

#[test]
fn launching_while_chrome_is_still_closing_waits_for_the_mark_up_to_five_seconds() {
    let state = TempState::new();
    let host = BrowserHost::new(Some(state.path()));
    let dir = host.profile_dir("alice").unwrap();

    // 閉じ終わり前（ポートファイルあり・ポート応答なし・印あり）で、5 秒以内に印が外れれば起動する
    let other = spawn(&dir, "closing=1500");
    wait_for("the closing Chrome", || {
        dir.join("DevToolsActivePort").exists() && profile_in_use(&dir)
    });
    let began = Instant::now();
    let mut chrome = launch_or_attach(&options(&dir, true), &never()).unwrap();
    let waited = began.elapsed();
    assert!(chrome.owned_by_tool());
    assert!(waited >= Duration::from_millis(1000) && waited < Duration::from_secs(5));
    let client = CdpClient::connect(chrome.browser_ws_url()).unwrap();
    chrome.close(Some(&client));
    client.close();
    assert_eq!(launches(&read_trace(&dir)), 2);
    kill(other);

    // 外れなければ、5 秒待って BROWSER_PROFILE_IN_USE
    let dir = host.profile_dir("bob").unwrap();
    let other = spawn(&dir, "closing=12000");
    wait_for("the closing Chrome", || {
        dir.join("DevToolsActivePort").exists() && profile_in_use(&dir)
    });
    let began = Instant::now();
    let error = launch_or_attach(&options(&dir, true), &never())
        .err()
        .expect("must not start");
    let waited = began.elapsed();
    assert_eq!(error, BrowserError::ProfileInUse);
    assert!(waited >= Duration::from_millis(4500) && waited < Duration::from_secs(9));
    assert_eq!(launches(&read_trace(&dir)), 1);
    kill(other);
}

#[test]
fn a_profile_in_use_without_a_port_file_is_reported_without_waiting() {
    let state = TempState::new();
    let host = BrowserHost::new(Some(state.path()));
    let dir = host.profile_dir("alice").unwrap();
    let other = spawn(&dir, "no-debug-port");
    wait_for("the profile in-use mark", || profile_in_use(&dir));
    assert!(!dir.join("DevToolsActivePort").exists());

    let began = Instant::now();
    let error = launch_or_attach(&options(&dir, true), &never())
        .err()
        .expect("must not start");
    assert_eq!(error, BrowserError::ProfileInUse);
    assert!(began.elapsed() < Duration::from_secs(4));
    kill(other);
}

#[test]
fn open_login_window_replaces_a_remaining_headless_chrome_and_restarts_cleanly() {
    let state = TempState::new();
    let host = BrowserHost::new(Some(state.path()));
    let dir = host.profile_dir("alice").unwrap();
    // 終了処理が遅い Chrome（印の解放が遅れる）。ログイン用の窓は、すぐに閉じられるふり
    std::fs::write(
        dir.join("fake-scenario.txt"),
        "slow-release=1200,plain-exit=500",
    )
    .unwrap();

    // 画面なしの Chrome を、残りのタブつきで残す
    host.with_page_kept("alice", Purpose::Read, &never(), |page| {
        Ok((page.target_id().to_string(), Some(Duration::from_secs(60))))
    })
    .unwrap();
    assert!(dir.join("DevToolsActivePort").exists());

    let window = host
        .open_login_window("alice", LOGIN_URL, &never())
        .unwrap();
    wait_for("the second launch record", || {
        launches(&read_trace(&dir)) == 2
    });
    let trace = read_trace(&dir);
    let ports: Vec<bool> = trace
        .iter()
        .filter(|e| e["event"] == "launch")
        .map(|e| e["debugPort"].as_bool().unwrap())
        .collect();
    assert_eq!(ports, vec![true, false]);
    assert_eq!(calls(&trace, "Browser.close").len(), 1);

    assert_eq!(window.wait_closed(&never()).unwrap(), LoginEnd::Closed);
    // 窓が閉じた後も、次の操作は ProfileInUse にならない
    host.with_page("alice", Purpose::Read, &never(), |_| Ok(()))
        .unwrap();
    assert_eq!(launches(&read_trace(&dir)), 3);
}

/// 起動済みの Chrome につなぐだけの経路は、確かめた直後にその Chrome が終わっても、起動し直さない
#[test]
fn a_chrome_that_ends_right_after_it_answered_is_not_started_again() {
    let state = TempState::new();
    let host = BrowserHost::new(Some(state.path()));
    let dir = host.profile_dir("alice").unwrap();
    let mut other = spawn(&dir, "exit-after-version");
    wait_for("the port file", || dir.join("DevToolsActivePort").exists());

    host.close_kept_tabs("alice", &[], &never()).unwrap();
    assert_eq!(launches(&read_trace(&dir)), 1);
    let _ = other.wait();
}

/// 生きているのに CDP につなげない Chrome は失敗にして、残したタブの記録を消さない
#[test]
fn a_running_chrome_that_refuses_the_connection_keeps_the_tab_records() {
    let state = TempState::new();
    let host = BrowserHost::new(Some(state.path()));
    let dir = host.profile_dir("alice").unwrap();
    let other = spawn(&dir, "refuse-websocket");
    wait_for("the debug port", || attach_existing(&dir).is_some());
    let record = br#"{"tabs":[{"targetId":"A","pid":1,"expiresAt":1}]}"#;
    std::fs::write(dir.join("sessions.json"), record).unwrap();

    let error = host.close_kept_tabs("alice", &[], &never()).unwrap_err();
    assert!(matches!(error, BrowserError::Cdp(_)), "{error:?}");
    assert_eq!(std::fs::read(dir.join("sessions.json")).unwrap(), record);
    assert_eq!(launches(&read_trace(&dir)), 1);
    kill(other);
}

#[test]
fn a_remaining_headed_chrome_stops_an_operation_without_touching_it() {
    let state = TempState::new();
    let host = BrowserHost::new(Some(state.path()));
    let dir = host.profile_dir("alice").unwrap();
    let mut other = spawn_with(&dir, "", false);
    wait_for("the debug port", || attach_existing(&dir).is_some());

    let mut ran = false;
    let error = host
        .with_page("alice", Purpose::Read, &never(), |_| {
            ran = true;
            Ok(())
        })
        .unwrap_err();
    assert_eq!(error, BrowserError::ProfileInUse);
    assert!(!ran);
    let trace = read_trace(&dir);
    assert!(calls(&trace, "Target.createTarget").is_empty());
    assert!(calls(&trace, "Browser.close").is_empty());
    assert_eq!(launches(&trace), 1);
    // 画面ありの Chrome は閉じられていない
    assert!(attach_existing(&dir).is_some());
    assert!(matches!(other.try_wait(), Ok(None)));
    kill(other);
}

#[test]
fn a_kept_tab_that_cannot_be_recorded_is_closed_with_an_io_error() {
    let state = TempState::new();
    let host = BrowserHost::new(Some(state.path()));
    let dir = host.profile_dir("alice").unwrap();
    // sessions.json の場所に同名のフォルダーがあって、書き込めない
    std::fs::create_dir(dir.join("sessions.json")).unwrap();

    let mut kept = None;
    let error = host
        .with_page_kept("alice", Purpose::Read, &never(), |page| {
            kept = Some(page.target_id().to_string());
            Ok(((), Some(Duration::from_secs(60))))
        })
        .unwrap_err();
    assert!(matches!(error, BrowserError::Io(_)), "{error:?}");
    let trace = read_trace(&dir);
    let closed: Vec<&Value> = calls(&trace, "Target.closeTarget")
        .into_iter()
        .map(|c| &c["params"]["targetId"])
        .collect();
    assert_eq!(closed, vec![&json!(kept.unwrap())]);
    // 残りのタブが無いので Chrome も閉じる
    assert_eq!(calls(&trace, "Browser.close").len(), 1);
    assert!(dir.join("sessions.json").is_dir());
}

#[test]
fn a_broken_sessions_file_is_replaced_by_a_valid_one() {
    let state = TempState::new();
    let host = BrowserHost::new(Some(state.path()));
    let dir = host.profile_dir("alice").unwrap();
    std::fs::write(dir.join("sessions.json"), b"{ not json").unwrap();
    host.with_page("alice", Purpose::Read, &never(), |_| Ok(()))
        .unwrap();
    assert!(sessions_tabs(&dir).is_empty());

    // 未知の欄を含む記録も壊れたものとして扱い、作り直す
    std::fs::write(
        dir.join("sessions.json"),
        br#"{"tabs":[{"targetId":"A","pid":1,"expiresAt":1,"extra":true}]}"#,
    )
    .unwrap();
    host.with_page("alice", Purpose::Read, &never(), |_| Ok(()))
        .unwrap();
    assert!(sessions_tabs(&dir).is_empty());
}

#[test]
fn a_linked_sessions_file_is_not_followed() {
    let state = TempState::new();
    let host = BrowserHost::new(Some(state.path()));
    let dir = host.profile_dir("alice").unwrap();
    let outside = state.path().join("outside");
    std::fs::create_dir(&outside).unwrap();
    std::fs::write(outside.join("keep.txt"), b"keep").unwrap();
    let link = dir.join("sessions.json");
    assert!(make_dir_link(&link, &outside));

    host.with_page("alice", Purpose::Read, &never(), |_| Ok(()))
        .unwrap();
    let names: Vec<_> = std::fs::read_dir(&outside)
        .unwrap()
        .map(|e| e.unwrap().file_name())
        .collect();
    assert_eq!(names, vec![std::ffi::OsString::from("keep.txt")]);
    assert_eq!(std::fs::read(outside.join("keep.txt")).unwrap(), b"keep");
    remove_dir_link(&link);
}

#[test]
fn a_linked_lock_file_or_profile_is_refused_before_any_chrome_starts() {
    let state = TempState::new();
    let host = BrowserHost::new(Some(state.path()));
    let outside = state.path().join("outside");
    std::fs::create_dir(&outside).unwrap();

    // ロックファイルがリンク
    let dir = host.profile_dir("alice").unwrap();
    let lock_link = dir.join("plumivox-profile.lock");
    assert!(make_dir_link(&lock_link, &outside));
    let error = host
        .with_page("alice", Purpose::Read, &never(), |_| Ok(()))
        .unwrap_err();
    assert!(matches!(error, BrowserError::Io(_)), "{error:?}");
    assert!(read_trace(&dir).is_empty());
    remove_dir_link(&lock_link);

    // プロファイルのフォルダーがリンク
    let profile = host.profile_path("bob").unwrap();
    std::fs::create_dir_all(profile.parent().unwrap()).unwrap();
    assert!(make_dir_link(&profile, &outside));
    assert!(!host.profile_exists("bob"));
    let error = host
        .with_page("bob", Purpose::Read, &never(), |_| Ok(()))
        .unwrap_err();
    assert!(matches!(error, BrowserError::Io(_)), "{error:?}");
    assert!(matches!(host.profile_dir("bob"), Err(BrowserError::Io(_))));
    remove_dir_link(&profile);
    // リンク先には何も作られていない
    assert_eq!(std::fs::read_dir(&outside).unwrap().count(), 0);
}

#[test]
fn tabs_of_vanished_processes_and_missing_tabs_are_cleaned_up() {
    let state = TempState::new();
    let host = BrowserHost::new(Some(state.path()));
    let dir = host.profile_dir("alice").unwrap();
    let kept = host
        .with_page_kept("alice", Purpose::Read, &never(), |page| {
            Ok((page.target_id().to_string(), Some(Duration::from_secs(600))))
        })
        .unwrap();
    assert_eq!(sessions_tabs(&dir).len(), 1);

    // 持ち主の pid が消えたタブと、Chrome に実体の無いタブ
    let expires = now_secs() + 3600;
    let file = json!({ "tabs": [
        { "targetId": kept, "pid": dead_pid(), "expiresAt": expires },
        { "targetId": "GHOST-TAB-1", "pid": std::process::id(), "expiresAt": expires },
    ]});
    std::fs::write(dir.join("sessions.json"), file.to_string()).unwrap();

    host.with_page("alice", Purpose::Read, &never(), |_| Ok(()))
        .unwrap();
    let trace = read_trace(&dir);
    let closed: Vec<Value> = calls(&trace, "Target.closeTarget")
        .iter()
        .map(|c| c["params"]["targetId"].clone())
        .collect();
    assert!(closed.contains(&json!(kept)));
    // 実体の無いタブには閉じる要求を送らない
    assert!(!closed.contains(&json!("GHOST-TAB-1")));
    assert!(sessions_tabs(&dir).is_empty());
    assert_eq!(calls(&trace, "Browser.close").len(), 1);
}

#[test]
fn the_startup_sweep_closes_tabs_left_by_a_killed_process_and_then_the_chrome() {
    let state = TempState::new();
    let host = BrowserHost::new(Some(state.path()));
    let dir = host.profile_dir("alice").unwrap();
    let kept = host
        .with_page_kept("alice", Purpose::Read, &never(), |page| {
            Ok((page.target_id().to_string(), Some(Duration::from_secs(600))))
        })
        .unwrap();
    let expires = now_secs() + 3600;

    // 持ち主が生きている期限内のタブには触れない（Chrome にも要求を送らない）
    let before = calls(&read_trace(&dir), "Target.getTargets").len();
    host.reap_stale(&never());
    let trace = read_trace(&dir);
    assert_eq!(calls(&trace, "Target.getTargets").len(), before);
    assert!(calls(&trace, "Browser.close").is_empty());
    assert_eq!(sessions_tabs(&dir).len(), 1);

    // 強制終了された持ち主（pid が消えた）のタブは、次の起動の掃除が閉じ、残りが無くなった Chrome も閉じる
    let file = json!({ "tabs": [
        { "targetId": kept, "pid": dead_pid(), "expiresAt": expires },
    ]});
    std::fs::write(dir.join("sessions.json"), file.to_string()).unwrap();
    host.reap_stale(&never());
    let trace = read_trace(&dir);
    assert!(
        calls(&trace, "Target.closeTarget")
            .iter()
            .any(|c| c["params"]["targetId"] == kept)
    );
    assert_eq!(calls(&trace, "Browser.close").len(), 1);
    assert!(sessions_tabs(&dir).is_empty());
    assert!(!dir.join("DevToolsActivePort").exists());
}

#[test]
fn a_kept_tab_is_closed_once_it_is_older_than_the_lifetime_cap_even_if_it_was_extended() {
    let state = TempState::new();
    let host = BrowserHost::new(Some(state.path()));
    let dir = host.profile_dir("alice").unwrap();
    let kept = host
        .with_page_kept("alice", Purpose::Read, &never(), |page| {
            Ok((page.target_id().to_string(), Some(Duration::from_secs(600))))
        })
        .unwrap();
    // 最初に残してから 31 分。期限（expiresAt）は先で、持ち主も生きている
    let file = json!({ "tabs": [
        { "targetId": kept, "pid": std::process::id(), "expiresAt": now_secs() + 600,
          "createdAt": now_secs() - 31 * 60 },
    ]});
    std::fs::write(dir.join("sessions.json"), file.to_string()).unwrap();
    host.reap_stale(&never());
    let trace = read_trace(&dir);
    assert!(
        calls(&trace, "Target.closeTarget")
            .iter()
            .any(|c| c["params"]["targetId"] == kept)
    );
    assert_eq!(calls(&trace, "Browser.close").len(), 1);
    assert!(sessions_tabs(&dir).is_empty());
}

#[test]
fn a_kept_tab_closed_after_reuse_leaves_no_chrome_even_while_it_is_still_listed() {
    let state = TempState::new();
    let host = BrowserHost::new(Some(state.path()));
    let dir = host.profile_dir("alice").unwrap();
    std::fs::write(dir.join("fake-scenario.txt"), "close-lingers").unwrap();
    let kept = host
        .with_page_kept("alice", Purpose::Read, &never(), |page| {
            Ok((page.target_id().to_string(), Some(Duration::from_secs(600))))
        })
        .unwrap();
    host.with_existing_page("alice", Purpose::Read, &kept, &never(), |_| Ok(((), None)))
        .unwrap()
        .expect("the kept tab exists");
    assert!(sessions_tabs(&dir).is_empty());
    assert_eq!(calls(&read_trace(&dir), "Browser.close").len(), 1);
}

#[test]
fn extending_a_kept_tab_keeps_its_first_kept_time() {
    let state = TempState::new();
    let host = BrowserHost::new(Some(state.path()));
    let dir = host.profile_dir("alice").unwrap();
    let kept = host
        .with_page_kept("alice", Purpose::Read, &never(), |page| {
            Ok((page.target_id().to_string(), Some(Duration::from_secs(600))))
        })
        .unwrap();
    let first = sessions_tabs(&dir)[0]["createdAt"].as_u64().unwrap();
    assert!(first > 0);
    // 10 分前に残したことにして、つなぎ直して延長する（作成時刻は引き継がれ、数え直されない）
    let earlier = first - 600;
    let file = json!({ "tabs": [
        { "targetId": kept, "pid": std::process::id(), "expiresAt": now_secs() + 600,
          "createdAt": earlier },
    ]});
    std::fs::write(dir.join("sessions.json"), file.to_string()).unwrap();
    host.with_existing_page("alice", Purpose::Read, &kept, &never(), |_| {
        Ok(((), Some(Duration::from_secs(600))))
    })
    .unwrap()
    .expect("the kept tab exists");
    assert_eq!(
        sessions_tabs(&dir)[0]["createdAt"].as_u64().unwrap(),
        earlier
    );
    host.close_kept_tabs("alice", &[kept], &never()).unwrap();
}

#[test]
fn the_fake_chrome_trace_drops_cookie_and_storage_params() {
    let state = TempState::new();
    let host = BrowserHost::new(Some(state.path()));
    let dir = host.profile_dir("alice").unwrap();
    let mut chrome = launch_or_attach(&options(&dir, true), &never()).unwrap();
    let client = CdpClient::connect(chrome.browser_ws_url()).unwrap();
    let wait = Duration::from_secs(10);
    let cookie_methods = [
        "Network.setCookie",
        "Network.getCookies",
        "Network.getAllCookies",
        "Storage.getCookies",
        "Storage.clearDataForOrigin",
    ];
    for method in cookie_methods {
        client
            .send(
                method,
                Some(json!({ "name": "auth_token", "value": "SECRET-VALUE", "origin": "https://x.com" })),
                None,
                wait,
            )
            .unwrap();
    }
    client
        .send(
            "Target.createTarget",
            Some(json!({ "url": "about:blank" })),
            None,
            wait,
        )
        .unwrap();
    chrome.close(Some(&client));
    client.close();

    let trace = read_trace(&dir);
    for method in cookie_methods {
        let recorded = calls(&trace, method);
        assert_eq!(recorded.len(), 1, "{method}");
        assert!(recorded[0]["params"].is_null(), "{method}");
    }
    let text = serde_json::to_string(&trace).unwrap();
    assert!(!text.contains("SECRET-VALUE") && !text.contains("auth_token"));
    // 他のメソッドの params は残る
    assert_eq!(
        calls(&trace, "Target.createTarget")[0]["params"]["url"],
        "about:blank"
    );
}

/// 起動してすぐ終わる実行ファイル（DevTools のポートを書かないまま終わる Chrome のふり）。偽 Chrome の場面を足さずに、
/// 起動の失敗経路を確かめる。引数は無視され、標準入力は null なので、待たずに終わる
fn instantly_exiting_program() -> std::path::PathBuf {
    #[cfg(windows)]
    {
        let root = std::env::var_os("SystemRoot").unwrap_or_else(|| "C:\\Windows".into());
        std::path::Path::new(&root).join("System32").join("cmd.exe")
    }
    #[cfg(not(windows))]
    {
        std::path::PathBuf::from("/usr/bin/true")
    }
}

fn options_with(chrome_path: std::path::PathBuf, dir: &std::path::Path) -> ChromeLaunchOptions {
    ChromeLaunchOptions {
        chrome_path,
        user_data_dir: dir.to_path_buf(),
        headless: true,
    }
}

mod launch_failures {
    use super::*;

    fn profile_dir() -> (TempState, std::path::PathBuf) {
        let state = TempState::new();
        let dir = BrowserHost::new(Some(state.path()))
            .profile_dir("alice")
            .unwrap();
        (state, dir)
    }

    #[test]
    fn a_chrome_path_that_does_not_exist_is_unavailable() {
        let (_state, dir) = profile_dir();
        let missing = dir.join("no-such-chrome.exe");
        let error = launch_or_attach(&options_with(missing, &dir), &never())
            .err()
            .expect("must not start");
        assert_eq!(
            error,
            BrowserError::Unavailable("Chrome could not be started".to_string())
        );
    }

    #[test]
    fn a_chrome_that_exits_before_opening_a_debug_port_is_unavailable() {
        let (_state, dir) = profile_dir();
        let error = launch_or_attach(&options_with(instantly_exiting_program(), &dir), &never())
            .err()
            .expect("must not start");
        assert_eq!(
            error,
            BrowserError::Unavailable("Chrome exited right after starting".to_string())
        );
    }

    #[test]
    fn a_cancel_during_the_wait_for_the_debug_port_stops_the_launch() {
        let (_state, dir) = profile_dir();
        let token = tokio_util::sync::CancellationToken::new();
        token.cancel();
        let error = launch_or_attach(
            &options_with(instantly_exiting_program(), &dir),
            &CancelSignal::new(token),
        )
        .err()
        .expect("must not start");
        assert_eq!(error, BrowserError::Cancelled);
    }

    #[test]
    fn a_failed_launch_leaves_no_port_file_and_keeps_the_profile() {
        let (_state, dir) = profile_dir();
        let _ = launch_or_attach(&options_with(instantly_exiting_program(), &dir), &never());
        assert_eq!(
            (dir.is_dir(), dir.join("DevToolsActivePort").exists()),
            (true, false)
        );
    }

    #[test]
    fn a_login_chrome_path_that_does_not_exist_is_unavailable() {
        let (_state, dir) = profile_dir();
        let error = launch_login_chrome(&dir.join("no-such-chrome.exe"), &dir, LOGIN_URL)
            .err()
            .expect("must not start");
        assert_eq!(
            error,
            BrowserError::Unavailable("Chrome could not be started".to_string())
        );
    }
}
