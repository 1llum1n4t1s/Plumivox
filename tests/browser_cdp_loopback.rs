//! CDP クライアントの送受信を、127.0.0.1 に立てた偽の WebSocket サーバーで確かめる（Chrome は使わない）。
//! - 応答待ちの間にもイベントを受け取れる
//! - 分割して遅れて届く大きなメッセージを組み立てられる
//! - 切断時に応答待ちのコマンドが（時間切れを待たずに）失敗する
//! - 取消で応答待ちをやめる
//! - 遷移中の beforeunload ダイアログは「留まる」を選んで中止する

use std::io::Write;
use std::net::{TcpListener, TcpStream};
use std::sync::{Arc, Mutex};
use std::thread::JoinHandle;
use std::time::{Duration, Instant};

use plumivox::browser::BrowserError;
use plumivox::browser::cancel::CancelSignal;
use plumivox::browser::cdp::CdpClient;
use plumivox::browser::page::CdpPage;
use serde_json::{Value, json};
use tokio_util::sync::CancellationToken;
use tungstenite::{Message, WebSocket};

/// 偽サーバーを立て、接続 1 本を `serve` に渡す
fn fake_server(
    serve: impl FnOnce(WebSocket<TcpStream>) + Send + 'static,
) -> (String, JoinHandle<()>) {
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let port = listener.local_addr().unwrap().port();
    let handle = std::thread::spawn(move || {
        let (stream, _) = listener.accept().unwrap();
        let ws = tungstenite::accept(stream).unwrap();
        serve(ws);
    });
    (
        format!("ws://127.0.0.1:{port}/devtools/browser/test"),
        handle,
    )
}

fn read_command(ws: &mut WebSocket<TcpStream>) -> Option<Value> {
    loop {
        match ws.read() {
            Ok(Message::Text(t)) => return serde_json::from_str(t.as_str()).ok(),
            Ok(Message::Close(_)) | Err(_) => return None,
            Ok(_) => continue,
        }
    }
}

fn send_json(ws: &mut WebSocket<TcpStream>, v: Value) {
    ws.send(Message::text(v.to_string())).unwrap();
}

/// 相手が閉じるまで読み捨てる
fn drain(mut ws: WebSocket<TcpStream>) {
    while ws.read().is_ok() {}
}

#[test]
fn events_arrive_while_waiting_for_a_response() {
    let (url, server) = fake_server(|mut ws| {
        let cmd = read_command(&mut ws).unwrap();
        let id = cmd["id"].as_u64().unwrap();
        assert_eq!(cmd["method"], "Test.slow");
        assert_eq!(cmd["sessionId"], "S1");
        // 応答より先にイベントを送り、応答は少し遅らせる
        send_json(
            &mut ws,
            json!({ "method": "Page.loadEventFired", "params": { "timestamp": 1 }, "sessionId": "S1" }),
        );
        std::thread::sleep(Duration::from_millis(200));
        send_json(&mut ws, json!({ "id": id, "result": { "ok": true } }));
        // エラー応答も確かめる
        let cmd = read_command(&mut ws).unwrap();
        send_json(
            &mut ws,
            json!({ "id": cmd["id"], "error": { "code": -32000, "message": "denied" } }),
        );
        drain(ws);
    });

    let client = CdpClient::connect(&url).unwrap();
    let sub = client.subscribe(|e| e.method == "Page.loadEventFired");
    let result = client
        .send("Test.slow", None, Some("S1"), Duration::from_secs(5))
        .unwrap();
    assert_eq!(result["ok"], true);
    // 応答を待っている間に届いたイベントが、購読に入っている
    let event = sub
        .recv(Duration::from_millis(10), None)
        .unwrap()
        .expect("event");
    assert_eq!(event.session_id.as_deref(), Some("S1"));

    let err = client.send("Test.fail", None, None, Duration::from_secs(5));
    assert_eq!(err, Err(BrowserError::Cdp("denied".to_string())));

    client.close();
    server.join().unwrap();
}

#[test]
fn a_large_message_split_across_slow_writes_is_reassembled() {
    let big = "あ".repeat(1_000_000); // 3 MB
    let expected = big.clone();
    let (url, server) = fake_server(move |mut ws| {
        let cmd = read_command(&mut ws).unwrap();
        let payload = json!({ "id": cmd["id"], "result": { "data": big } })
            .to_string()
            .into_bytes();
        // テキストフレーム（FIN・マスクなし・64 bit 長）を手で組み、少しずつ間をあけて書く
        let mut frame = vec![0x81u8, 127];
        frame.extend_from_slice(&(payload.len() as u64).to_be_bytes());
        frame.extend_from_slice(&payload);
        let stream = ws.get_mut();
        for chunk in frame.chunks(256 * 1024) {
            stream.write_all(chunk).unwrap();
            stream.flush().unwrap();
            std::thread::sleep(Duration::from_millis(20));
        }
        drain(ws);
    });

    let client = CdpClient::connect(&url).unwrap();
    let result = client
        .send("Runtime.evaluate", None, None, Duration::from_secs(10))
        .unwrap();
    assert_eq!(result["data"].as_str().unwrap(), expected);
    client.close();
    server.join().unwrap();
}

#[test]
fn a_dropped_connection_fails_pending_commands_immediately() {
    let (url, server) = fake_server(|mut ws| {
        let _ = read_command(&mut ws);
        // Close フレームを送らずに TCP を切る
        let _ = ws.get_mut().shutdown(std::net::Shutdown::Both);
    });

    let client = CdpClient::connect(&url).unwrap();
    let started = Instant::now();
    let r = client.send("Browser.getVersion", None, None, Duration::from_secs(20));
    assert!(matches!(r, Err(BrowserError::Cdp(_))), "{r:?}");
    assert!(
        started.elapsed() < Duration::from_secs(5),
        "waited until the timeout"
    );
    server.join().unwrap();

    // 切断後は新しいコマンドもすぐ失敗し、接続は切れた扱いになる
    let deadline = Instant::now() + Duration::from_secs(2);
    while client.is_connected() && Instant::now() < deadline {
        std::thread::sleep(Duration::from_millis(10));
    }
    assert!(!client.is_connected());
    assert!(matches!(
        client.send("Browser.getVersion", None, None, Duration::from_secs(1)),
        Err(BrowserError::Cdp(_))
    ));
}

#[test]
fn cancelling_stops_waiting_for_a_response() {
    let (url, server) = fake_server(|mut ws| {
        // 応答を返さない
        let _ = read_command(&mut ws);
        drain(ws);
    });
    let client = CdpClient::connect(&url).unwrap();
    let token = CancellationToken::new();
    let cancel = CancelSignal::new(token.clone());
    std::thread::spawn(move || {
        std::thread::sleep(Duration::from_millis(200));
        token.cancel();
    });
    let started = Instant::now();
    let r = client.send_with_cancel(
        "Test.never",
        None,
        None,
        Duration::from_secs(20),
        Some(&cancel),
    );
    assert_eq!(r, Err(BrowserError::Cancelled));
    assert!(started.elapsed() < Duration::from_secs(5));
    client.close();
    server.join().unwrap();
}

#[test]
fn a_bounded_navigation_counts_the_command_reply_within_its_limit() {
    let (url, server) = fake_server(move |mut ws| {
        while let Some(cmd) = read_command(&mut ws) {
            // Page.navigate の応答は遅れ、load は来ない
            if cmd["method"] == "Page.navigate" {
                std::thread::sleep(Duration::from_millis(1000));
            }
            send_json(
                &mut ws,
                json!({ "id": cmd["id"], "result": { "loaderId": "L" } }),
            );
        }
    });

    let client = CdpClient::connect(&url).unwrap();
    let page = CdpPage::new(client.clone(), "S1".to_string(), "T1".to_string());
    let (begun, mut loader) = (Instant::now(), None);
    let r = page.navigate_within(
        "https://example.com/",
        Duration::from_millis(1500),
        &CancelSignal::never(),
        &mut loader,
    );
    let elapsed = begun.elapsed();
    assert!(matches!(r, Err(BrowserError::Timeout(_))), "{r:?}");
    assert_eq!(loader.as_deref(), Some("L"));
    assert!(elapsed < Duration::from_millis(2200), "{elapsed:?}");
    client.close();
    server.join().unwrap();
}

#[test]
fn navigation_stays_on_the_page_when_beforeunload_opens() {
    let seen = Arc::new(Mutex::new(Vec::<Value>::new()));
    let seen_server = seen.clone();
    let (url, server) = fake_server(move |mut ws| {
        while let Some(cmd) = read_command(&mut ws) {
            seen_server.lock().unwrap().push(cmd.clone());
            let id = cmd["id"].clone();
            match cmd["method"].as_str().unwrap() {
                "Page.navigate" => {
                    send_json(&mut ws, json!({ "id": id, "result": { "frameId": "F" } }));
                    send_json(
                        &mut ws,
                        json!({ "method": "Page.javascriptDialogOpening", "params": { "type": "beforeunload", "message": "" }, "sessionId": "S1" }),
                    );
                }
                _ => send_json(&mut ws, json!({ "id": id, "result": {} })),
            }
        }
    });

    let client = CdpClient::connect(&url).unwrap();
    let page = CdpPage::new(client.clone(), "S1".to_string(), "T1".to_string());
    let r = page.navigate("https://example.com/", &CancelSignal::never());
    assert!(matches!(r, Err(BrowserError::Cdp(_))), "{r:?}");
    client.close();
    server.join().unwrap();

    let seen = seen.lock().unwrap();
    let dialog = seen
        .iter()
        .find(|c| c["method"] == "Page.handleJavaScriptDialog")
        .expect("dialog response");
    assert_eq!(dialog["params"]["accept"], false);
    assert_eq!(dialog["sessionId"], "S1");
}
