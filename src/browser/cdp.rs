//! Chrome DevTools Protocol クライアント。
//!
//! ブラウザレベルの WebSocket エンドポイント（loopback の ws:// のみ・TLS なし）に接続し、
//! flatten モードの sessionId ルーティングでコマンド送信・イベント受信を行う。
//!
//! 送受信の作り:
//! - WebSocket は 1 本の入出力スレッドだけが持つ。ソケットは非ブロッキングにし、
//!   tungstenite が再開可能として扱う `WouldBlock` の経路で読み書きする（読み取りタイムアウトは使わない）。
//! - コマンドは送信用のチャネルで入出力スレッドへ渡し、応答は id ごとのチャネルで受け取る。
//! - イベントは購読（[`Subscription`]）ごとのチャネルへ配る。コマンドの応答待ちの間も届く
//!   （`Page.loadEventFired` と beforeunload の `Page.javascriptDialogOpening` を取りこぼさないため）。
//! - 接続が切れたら、応答待ちのコマンドと購読はすべて失敗させる。
//! - 応答・イベントの本文（要求ヘッダー・Cookie を含みうる）はログにも出さない。

use std::collections::HashMap;
use std::io::ErrorKind;
use std::net::{SocketAddr, TcpStream, ToSocketAddrs};
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::mpsc::{self, Receiver, RecvTimeoutError, Sender, TryRecvError};
use std::sync::{Arc, Mutex};
use std::thread::JoinHandle;
use std::time::{Duration, Instant};

use serde_json::{Value, json};
use tungstenite::protocol::WebSocketConfig;
use tungstenite::{Message, WebSocket};
use url::{Host, Url};

use super::BrowserError;
use super::cancel::CancelSignal;

type Result<T> = std::result::Result<T, BrowserError>;

/// 既定の応答待ち時間
pub const DEFAULT_TIMEOUT: Duration = Duration::from_secs(30);

/// CDP イベント（method + params + 発生元 sessionId）
#[derive(Debug, Clone, PartialEq)]
pub struct CdpEvent {
    pub method: String,
    pub params: Value,
    pub session_id: Option<String>,
}

type EventFilter = Box<dyn Fn(&CdpEvent) -> bool + Send>;

struct Subscriber {
    id: u64,
    filter: EventFilter,
    tx: Sender<CdpEvent>,
}

/// 入出力スレッドと共有する状態
struct Shared {
    pending: Mutex<HashMap<u64, Sender<Result<Value>>>>,
    subscribers: Mutex<Vec<Subscriber>>,
    alive: AtomicBool,
}

enum Outgoing {
    Text(String),
    Close,
}

/// CDP クライアント
pub struct CdpClient {
    shared: Arc<Shared>,
    outgoing: Mutex<Option<Sender<Outgoing>>>,
    next_id: AtomicU64,
    next_subscriber: AtomicU64,
    thread: Mutex<Option<JoinHandle<()>>>,
    disposed: AtomicBool,
}

/// 受け取る 1 フレームの上限（本文の上限 10 MiB × JSON のエスケープで最悪 6 倍）
const MAX_FRAME_BYTES: usize = 64 * 1024 * 1024;

/// 接続が閉じられたときのエラー（応答待ち・送信・イベント待ちで共通）
fn connection_closed() -> BrowserError {
    BrowserError::Cdp("the CDP connection was closed".to_string())
}

/// 接続先を検証し、loopback のアドレスだけを返す。
/// `ws://` 以外・loopback（127.0.0.0/8、::1、localhost）以外のホストは拒否する。
/// `localhost` は名前解決の結果もすべて loopback のときだけ受け入れる。
fn resolve_loopback(ws_url: &str) -> Result<SocketAddr> {
    let url = Url::parse(ws_url.trim())
        .map_err(|_| BrowserError::Cdp("invalid WebSocket URL".to_string()))?;
    if url.scheme() != "ws" {
        return Err(BrowserError::Cdp(
            "refusing to connect to anything other than ws://".to_string(),
        ));
    }
    let port = url
        .port_or_known_default()
        .ok_or_else(|| BrowserError::Cdp("invalid WebSocket URL".to_string()))?;
    let refused = || BrowserError::Cdp("refusing to connect to a non-loopback host".to_string());
    match url.host().ok_or_else(refused)? {
        Host::Ipv4(ip) if ip.is_loopback() => Ok(SocketAddr::new(ip.into(), port)),
        Host::Ipv6(ip) if ip.is_loopback() => Ok(SocketAddr::new(ip.into(), port)),
        Host::Domain(name) if name.eq_ignore_ascii_case("localhost") => {
            let addrs: Vec<SocketAddr> = (name, port)
                .to_socket_addrs()
                .map_err(|_| BrowserError::Cdp("cannot resolve the destination".to_string()))?
                .collect();
            if addrs.iter().any(|a| !a.ip().is_loopback()) {
                return Err(refused());
            }
            addrs
                .into_iter()
                .next()
                .ok_or_else(|| BrowserError::Cdp("cannot resolve the destination".to_string()))
        }
        _ => Err(refused()),
    }
}

impl CdpClient {
    /// ブラウザレベルの WebSocket エンドポイント（`ws://127.0.0.1:<port>/devtools/browser/<id>`）に接続する
    pub fn connect(ws_url: &str) -> Result<Arc<CdpClient>> {
        let addr = resolve_loopback(ws_url)?;
        let stream = TcpStream::connect_timeout(&addr, Duration::from_secs(10))
            .map_err(|_| BrowserError::Cdp("cannot connect to CDP".to_string()))?;
        let _ = stream.set_nodelay(true);
        // ハンドシェイクは同期で済ませ、その後で非ブロッキングに切り替える
        let _ = stream.set_read_timeout(Some(Duration::from_secs(10)));
        let config = WebSocketConfig::default().max_frame_size(Some(MAX_FRAME_BYTES));
        let (ws, _response) =
            tungstenite::client::client_with_config(ws_url.trim(), stream, Some(config))
                .map_err(|_| BrowserError::Cdp("the CDP WebSocket handshake failed".to_string()))?;
        ws.get_ref().set_read_timeout(None)?;
        ws.get_ref().set_nonblocking(true)?;

        let shared = Arc::new(Shared {
            pending: Mutex::new(HashMap::new()),
            subscribers: Mutex::new(Vec::new()),
            alive: AtomicBool::new(true),
        });
        let (tx, rx) = mpsc::channel();
        let thread_shared = shared.clone();
        let handle = std::thread::Builder::new()
            .name("plumivox-cdp".to_string())
            .spawn(move || io_loop(ws, rx, thread_shared))?;

        Ok(Arc::new(CdpClient {
            shared,
            outgoing: Mutex::new(Some(tx)),
            next_id: AtomicU64::new(0),
            next_subscriber: AtomicU64::new(0),
            thread: Mutex::new(Some(handle)),
            disposed: AtomicBool::new(false),
        }))
    }

    /// 接続が生きているか（利用者が Chrome を閉じると false になる）
    pub fn is_connected(&self) -> bool {
        !self.disposed.load(Ordering::SeqCst) && self.shared.alive.load(Ordering::SeqCst)
    }

    /// CDP コマンドを送信して result を返す（取消は見ない。終了処理の `Browser.close` などに使う）
    pub fn send(
        &self,
        method: &str,
        params: Option<Value>,
        session_id: Option<&str>,
        timeout: Duration,
    ) -> Result<Value> {
        self.send_with_cancel(method, params, session_id, timeout, None)
    }

    /// CDP コマンドを送信して result を返す。エラー応答は `Cdp`、時間切れは `Timeout`、取消は `Cancelled`
    pub fn send_with_cancel(
        &self,
        method: &str,
        params: Option<Value>,
        session_id: Option<&str>,
        timeout: Duration,
        cancel: Option<&CancelSignal>,
    ) -> Result<Value> {
        if !self.is_connected() {
            return Err(connection_closed());
        }
        let id = self.next_id.fetch_add(1, Ordering::SeqCst) + 1;
        let (tx, rx) = mpsc::channel();
        self.shared.pending.lock().expect("pending").insert(id, tx);

        let mut payload = json!({ "id": id, "method": method });
        if let Some(p) = params {
            payload["params"] = p;
        }
        if let Some(s) = session_id {
            payload["sessionId"] = Value::String(s.to_string());
        }

        let sent = self
            .outgoing
            .lock()
            .expect("outgoing")
            .as_ref()
            .map(|o| o.send(Outgoing::Text(payload.to_string())).is_ok())
            .unwrap_or(false);
        let result = if sent {
            wait_channel(&rx, timeout, cancel).unwrap_or_else(|e| match e {
                WaitError::Timeout => Err(BrowserError::Timeout(format!(
                    "waiting for the response to CDP command {method}"
                ))),
                WaitError::Cancelled => Err(BrowserError::Cancelled),
                WaitError::Closed => Err(connection_closed()),
            })
        } else {
            Err(connection_closed())
        };
        self.shared.pending.lock().expect("pending").remove(&id);
        result
    }

    /// イベントを購読する（`filter` に一致するものだけが届く）。コマンドを送る「前」に購読すること（取りこぼし防止）
    pub fn subscribe(&self, filter: impl Fn(&CdpEvent) -> bool + Send + 'static) -> Subscription {
        let id = self.next_subscriber.fetch_add(1, Ordering::SeqCst);
        let (tx, rx) = mpsc::channel();
        self.shared
            .subscribers
            .lock()
            .expect("subscribers")
            .push(Subscriber {
                id,
                filter: Box::new(filter),
                tx,
            });
        // 既に切断されていたら、購読を残さず即座に「閉じた」扱いにする
        if !self.shared.alive.load(Ordering::SeqCst) {
            self.shared
                .subscribers
                .lock()
                .expect("subscribers")
                .retain(|s| s.id != id);
        }
        Subscription {
            id,
            rx,
            shared: self.shared.clone(),
        }
    }

    /// 接続を閉じる（多重呼び出しは無視）。入出力スレッドの終了を待つ
    pub fn close(&self) {
        if self.disposed.swap(true, Ordering::SeqCst) {
            return;
        }
        if let Some(tx) = self.outgoing.lock().expect("outgoing").take() {
            let _ = tx.send(Outgoing::Close);
        }
        if let Some(handle) = self.thread.lock().expect("thread").take() {
            let _ = handle.join();
        }
    }
}

impl Drop for CdpClient {
    fn drop(&mut self) {
        self.close();
    }
}

/// イベントの購読（drop すると購読をやめる）
pub struct Subscription {
    id: u64,
    rx: Receiver<CdpEvent>,
    shared: Arc<Shared>,
}

impl Subscription {
    /// 次のイベントを待つ。時間切れは `Ok(None)`、切断は `Cdp`、取消は `Cancelled`
    pub fn recv(
        &self,
        timeout: Duration,
        cancel: Option<&CancelSignal>,
    ) -> Result<Option<CdpEvent>> {
        match wait_channel(&self.rx, timeout, cancel) {
            Ok(e) => Ok(Some(e)),
            Err(WaitError::Timeout) => Ok(None),
            Err(WaitError::Cancelled) => Err(BrowserError::Cancelled),
            Err(WaitError::Closed) => Err(connection_closed()),
        }
    }
}

impl Drop for Subscription {
    fn drop(&mut self) {
        if let Ok(mut subs) = self.shared.subscribers.lock() {
            subs.retain(|s| s.id != self.id);
        }
    }
}

#[derive(Debug, PartialEq)]
enum WaitError {
    Timeout,
    Cancelled,
    Closed,
}

/// チャネルを、取消を見ながら待つ
fn wait_channel<T>(
    rx: &Receiver<T>,
    timeout: Duration,
    cancel: Option<&CancelSignal>,
) -> std::result::Result<T, WaitError> {
    let deadline = Instant::now() + timeout;
    loop {
        if cancel.is_some_and(CancelSignal::is_cancelled) {
            return Err(WaitError::Cancelled);
        }
        let now = Instant::now();
        if now >= deadline {
            return Err(WaitError::Timeout);
        }
        let slice = (deadline - now).min(Duration::from_millis(50));
        match rx.recv_timeout(slice) {
            Ok(v) => return Ok(v),
            Err(RecvTimeoutError::Timeout) => continue,
            Err(RecvTimeoutError::Disconnected) => return Err(WaitError::Closed),
        }
    }
}

/// 入出力スレッド本体
fn io_loop(mut ws: WebSocket<TcpStream>, outgoing: Receiver<Outgoing>, shared: Arc<Shared>) {
    let mut needs_flush = false;
    let mut closing_since: Option<Instant> = None;
    loop {
        // 1) 届いているメッセージを読む
        let mut idle = false;
        match ws.read() {
            Ok(Message::Text(text)) => handle_message(text.as_str(), &shared),
            Ok(Message::Binary(bytes)) => {
                if let Ok(text) = std::str::from_utf8(&bytes) {
                    handle_message(text, &shared);
                }
            }
            Ok(Message::Close(_)) => break,
            // tungstenite が Pong を送信待ちに積むので書き出す
            Ok(Message::Ping(_)) => needs_flush = true,
            Ok(_) => {}
            Err(tungstenite::Error::Io(e)) if e.kind() == ErrorKind::WouldBlock => idle = true,
            Err(_) => break,
        }

        // 終了要求後は、相手の Close を一定時間だけ待つ
        if let Some(since) = closing_since
            && since.elapsed() > Duration::from_secs(2)
        {
            break;
        }

        // 2) 送信待ちを書き出す（読むものが無いときは少し待って CPU を空ける）
        let next = if closing_since.is_some() {
            // 終了要求の後は送るものが無い（送信側は切れていて即座に戻るので、空回りしないよう少し待つ）
            if idle {
                std::thread::sleep(Duration::from_millis(5));
            }
            None
        } else if idle && !needs_flush {
            match outgoing.recv_timeout(Duration::from_millis(5)) {
                Ok(m) => Some(m),
                Err(RecvTimeoutError::Timeout) => None,
                Err(RecvTimeoutError::Disconnected) => Some(Outgoing::Close),
            }
        } else {
            match outgoing.try_recv() {
                Ok(m) => Some(m),
                Err(TryRecvError::Empty) => None,
                Err(TryRecvError::Disconnected) => Some(Outgoing::Close),
            }
        };
        let mut batch: Vec<Outgoing> = next.into_iter().collect();
        while let Ok(m) = outgoing.try_recv() {
            batch.push(m);
        }
        let mut write_failed = false;
        for m in batch {
            let res = match m {
                Outgoing::Text(t) => ws.write(Message::text(t)),
                Outgoing::Close => {
                    if closing_since.is_none() {
                        closing_since = Some(Instant::now());
                        ws.close(None)
                    } else {
                        Ok(())
                    }
                }
            };
            match res {
                Ok(()) => needs_flush = true,
                Err(tungstenite::Error::Io(e)) if e.kind() == ErrorKind::WouldBlock => {
                    needs_flush = true
                }
                Err(tungstenite::Error::ConnectionClosed | tungstenite::Error::AlreadyClosed) => {}
                Err(_) => {
                    write_failed = true;
                    break;
                }
            }
        }
        if write_failed {
            break;
        }
        if needs_flush {
            match ws.flush() {
                Ok(()) => needs_flush = false,
                Err(tungstenite::Error::Io(e)) if e.kind() == ErrorKind::WouldBlock => {}
                Err(_) => break,
            }
        }
        if idle && needs_flush {
            // 書き込みが詰まっているときは少し待つ
            std::thread::sleep(Duration::from_millis(1));
        }
    }

    shared.alive.store(false, Ordering::SeqCst);
    // 先に送信チャネルの受け口を閉じる。これより後に登録された応答待ちは、送信に失敗してすぐエラーになる
    // （順序を逆にすると、片付けの直後に登録された応答待ちが時間切れまで残りうる）
    drop(outgoing);
    // 応答待ちと購読をすべて失敗させる（送信側を落とすと受信側は Disconnected になる）
    let pending: Vec<_> = shared
        .pending
        .lock()
        .map(|mut p| p.drain().collect())
        .unwrap_or_default();
    for (_, tx) in pending {
        let _ = tx.send(Err(connection_closed()));
    }
    if let Ok(mut subs) = shared.subscribers.lock() {
        subs.clear();
    }
}

/// 受信メッセージ 1 件を応答（id あり）またはイベント（method あり）として処理する
fn handle_message(text: &str, shared: &Shared) {
    // 応答の result・イベントの params は所有権ごと取り出す（大きな応答を深いコピーしないため）ので mut にする
    let Ok(mut root) = serde_json::from_str::<Value>(text) else {
        return;
    };
    if let Some(id) = root.get("id").and_then(Value::as_u64) {
        let tx = shared.pending.lock().ok().and_then(|mut p| p.remove(&id));
        let Some(tx) = tx else { return };
        let result = match root.get("error") {
            // エラー応答の message は Chrome 自身の文面（ページ・X 由来ではない）
            Some(err) => Err(BrowserError::Cdp(
                err.get("message")
                    .and_then(Value::as_str)
                    .map(str::to_string)
                    .unwrap_or_else(|| err.to_string()),
            )),
            // root はこの後使わないので、result を取り出して渡す（clone しない。無ければ Null）
            None => Ok(root
                .get_mut("result")
                .map(Value::take)
                .unwrap_or(Value::Null)),
        };
        let _ = tx.send(result);
    } else if let Some(method) = root.get("method").and_then(Value::as_str) {
        // method・sessionId を先に文字列にしてから params を取り出す（root の借用を先に終わらせるため）
        let method = method.to_string();
        let session_id = root
            .get("sessionId")
            .and_then(Value::as_str)
            .map(str::to_string);
        let event = CdpEvent {
            method,
            params: root
                .get_mut("params")
                .map(Value::take)
                .unwrap_or(Value::Null),
            session_id,
        };
        if let Ok(mut subs) = shared.subscribers.lock() {
            // 受け手が居なくなった購読は片付ける
            subs.retain(|s| !(s.filter)(&event) || s.tx.send(event.clone()).is_ok());
        }
    }
}

#[cfg(test)]
mod tests {
    /// tungstenite の既定（16 MiB）を超える 1 フレームの応答（大きい本文の `Network.getResponseBody`）も受け取る
    #[test]
    fn a_response_frame_larger_than_the_default_limit_is_received() {
        const SIZE: usize = 17 * 1024 * 1024;
        let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
        let url = format!("ws://{}/devtools/browser/x", listener.local_addr().unwrap());
        let server = std::thread::spawn(move || {
            let mut ws = tungstenite::accept(listener.accept().unwrap().0).unwrap();
            ws.read().unwrap();
            let body = "a".repeat(SIZE);
            let reply = format!(r#"{{"id":1,"result":{{"body":"{body}"}}}}"#);
            // 受け側が断ると送信は失敗しうる。結果は受け側で確かめる
            let _ = ws.send(tungstenite::Message::text(reply));
            let _ = ws.read();
        });
        let client = super::CdpClient::connect(&url).unwrap();
        let result = client.send("Test.body", None, None, std::time::Duration::from_secs(60));
        client.close();
        drop(client);
        server.join().unwrap();
        assert_eq!(result.unwrap()["body"].as_str().unwrap().len(), SIZE);
    }

    use super::*;
    use tokio_util::sync::CancellationToken;

    mod wait_channel {
        use super::*;

        const LONG: Duration = Duration::from_secs(5);

        #[test]
        fn a_value_that_is_already_waiting() {
            let (tx, rx) = mpsc::channel();
            tx.send(7).unwrap();
            assert_eq!(wait_channel(&rx, LONG, None), Ok(7));
        }

        #[test]
        fn a_value_sent_while_waiting() {
            let (tx, rx) = mpsc::channel();
            std::thread::spawn(move || {
                std::thread::sleep(Duration::from_millis(30));
                tx.send("late").unwrap();
            });
            assert_eq!(wait_channel(&rx, LONG, None), Ok("late"));
        }

        #[test]
        fn nothing_arriving_within_the_timeout() {
            let (_tx, rx) = mpsc::channel::<u8>();
            let began = Instant::now();
            let result = wait_channel(&rx, Duration::from_millis(60), None);
            assert_eq!(
                (result, began.elapsed() >= Duration::from_millis(60)),
                (Err(WaitError::Timeout), true)
            );
        }

        #[test]
        fn a_zero_timeout_does_not_even_look_at_a_waiting_value() {
            let (tx, rx) = mpsc::channel();
            tx.send(1).unwrap();
            assert_eq!(
                wait_channel(&rx, Duration::ZERO, None),
                Err(WaitError::Timeout)
            );
        }

        #[test]
        fn a_cancel_that_was_already_requested_wins_over_a_waiting_value() {
            let (tx, rx) = mpsc::channel();
            tx.send(1).unwrap();
            let token = CancellationToken::new();
            token.cancel();
            let cancel = CancelSignal::new(token);
            assert_eq!(
                wait_channel(&rx, LONG, Some(&cancel)),
                Err(WaitError::Cancelled)
            );
        }

        #[test]
        fn a_cancel_requested_while_waiting() {
            let (_tx, rx) = mpsc::channel::<u8>();
            let token = CancellationToken::new();
            let canceller = token.clone();
            std::thread::spawn(move || {
                std::thread::sleep(Duration::from_millis(30));
                canceller.cancel();
            });
            let began = Instant::now();
            let result = wait_channel(&rx, LONG, Some(&CancelSignal::new(token)));
            assert_eq!(
                (result, began.elapsed() < Duration::from_secs(2)),
                (Err(WaitError::Cancelled), true)
            );
        }

        #[test]
        fn a_cancel_signal_that_never_cancels() {
            let (tx, rx) = mpsc::channel();
            tx.send(3).unwrap();
            let cancel = CancelSignal::never();
            assert_eq!(wait_channel(&rx, LONG, Some(&cancel)), Ok(3));
        }

        #[test]
        fn a_sender_that_is_gone() {
            let (tx, rx) = mpsc::channel::<u8>();
            drop(tx);
            assert_eq!(wait_channel(&rx, LONG, None), Err(WaitError::Closed));
        }

        #[test]
        fn a_value_sent_before_the_sender_was_dropped_is_still_received() {
            let (tx, rx) = mpsc::channel();
            tx.send(9).unwrap();
            drop(tx);
            assert_eq!(wait_channel(&rx, LONG, None), Ok(9));
        }
    }

    mod handle_message {
        use super::*;

        fn shared() -> Shared {
            Shared {
                pending: Mutex::new(HashMap::new()),
                subscribers: Mutex::new(Vec::new()),
                alive: AtomicBool::new(true),
            }
        }

        fn await_response(shared: &Shared, id: u64) -> Receiver<Result<Value>> {
            let (tx, rx) = mpsc::channel();
            shared.pending.lock().unwrap().insert(id, tx);
            rx
        }

        fn subscribe(
            shared: &Shared,
            filter: impl Fn(&CdpEvent) -> bool + Send + 'static,
        ) -> Receiver<CdpEvent> {
            let (tx, rx) = mpsc::channel();
            let mut subscribers = shared.subscribers.lock().unwrap();
            let id = subscribers.len() as u64;
            subscribers.push(Subscriber {
                id,
                filter: Box::new(filter),
                tx,
            });
            rx
        }

        fn everything(_: &CdpEvent) -> bool {
            true
        }

        fn pending_ids(shared: &Shared) -> Vec<u64> {
            let mut ids: Vec<u64> = shared.pending.lock().unwrap().keys().copied().collect();
            ids.sort_unstable();
            ids
        }

        fn subscriber_count(shared: &Shared) -> usize {
            shared.subscribers.lock().unwrap().len()
        }

        #[test]
        fn a_response_hands_its_result_to_the_waiting_command() {
            let shared = shared();
            let rx = await_response(&shared, 1);
            handle_message(r#"{"id":1,"result":{"a":1}}"#, &shared);
            assert_eq!(rx.try_recv().unwrap(), Ok(json!({"a": 1})));
        }

        #[test]
        fn a_response_without_a_result_is_null() {
            let shared = shared();
            let rx = await_response(&shared, 1);
            handle_message(r#"{"id":1}"#, &shared);
            assert_eq!(rx.try_recv().unwrap(), Ok(Value::Null));
        }

        #[test]
        fn an_error_response_carries_the_chrome_message() {
            let shared = shared();
            let rx = await_response(&shared, 1);
            handle_message(
                r#"{"id":1,"error":{"code":-32000,"message":"boom"}}"#,
                &shared,
            );
            assert_eq!(
                rx.try_recv().unwrap(),
                Err(BrowserError::Cdp("boom".to_string()))
            );
        }

        #[test]
        fn an_error_response_without_a_message_carries_the_error_object() {
            let shared = shared();
            let rx = await_response(&shared, 1);
            handle_message(r#"{"id":1,"error":{"code":-32000}}"#, &shared);
            assert_eq!(
                rx.try_recv().unwrap(),
                Err(BrowserError::Cdp(r#"{"code":-32000}"#.to_string()))
            );
        }

        #[test]
        fn a_response_is_delivered_only_once() {
            let shared = shared();
            let rx = await_response(&shared, 1);
            handle_message(r#"{"id":1,"result":1}"#, &shared);
            handle_message(r#"{"id":1,"result":2}"#, &shared);
            let received: Vec<_> = rx.try_iter().collect();
            assert_eq!(received, vec![Ok(json!(1))]);
        }

        #[test]
        fn a_response_removes_only_its_own_waiter() {
            let shared = shared();
            let _first = await_response(&shared, 1);
            let _second = await_response(&shared, 2);
            handle_message(r#"{"id":1,"result":{}}"#, &shared);
            assert_eq!(pending_ids(&shared), vec![2]);
        }

        #[test]
        fn a_response_nobody_waits_for_is_dropped() {
            let shared = shared();
            let rx = await_response(&shared, 2);
            handle_message(r#"{"id":9,"result":{}}"#, &shared);
            assert_eq!(
                (pending_ids(&shared), rx.try_recv().is_err()),
                (vec![2], true)
            );
        }

        #[test]
        fn text_that_is_not_json_changes_nothing() {
            let shared = shared();
            let responses = await_response(&shared, 1);
            let events = subscribe(&shared, everything);
            handle_message("not json", &shared);
            assert_eq!(
                (
                    pending_ids(&shared),
                    responses.try_recv().is_err(),
                    events.try_recv().is_err()
                ),
                (vec![1], true, true)
            );
        }

        #[test]
        fn a_message_with_neither_an_id_nor_a_method_changes_nothing() {
            let shared = shared();
            let events = subscribe(&shared, everything);
            handle_message(r#"{"result":{}}"#, &shared);
            assert!(events.try_recv().is_err());
        }

        #[test]
        fn an_event_reaches_a_subscriber_with_its_method_params_and_session() {
            let shared = shared();
            let events = subscribe(&shared, everything);
            handle_message(
                r#"{"method":"Page.loadEventFired","params":{"timestamp":1},"sessionId":"S1"}"#,
                &shared,
            );
            assert_eq!(
                events.try_recv().unwrap(),
                CdpEvent {
                    method: "Page.loadEventFired".to_string(),
                    params: json!({"timestamp": 1}),
                    session_id: Some("S1".to_string()),
                }
            );
        }

        #[test]
        fn an_event_without_params_or_session_has_null_params_and_no_session() {
            let shared = shared();
            let events = subscribe(&shared, everything);
            handle_message(r#"{"method":"Target.targetDestroyed"}"#, &shared);
            assert_eq!(
                events.try_recv().unwrap(),
                CdpEvent {
                    method: "Target.targetDestroyed".to_string(),
                    params: Value::Null,
                    session_id: None,
                }
            );
        }

        #[test]
        fn an_id_that_is_not_a_number_is_treated_as_an_event() {
            let shared = shared();
            let events = subscribe(&shared, everything);
            handle_message(r#"{"id":"x","method":"A.b"}"#, &shared);
            assert_eq!(events.try_recv().map(|e| e.method), Ok("A.b".to_string()));
        }

        #[test]
        fn an_event_goes_only_to_subscribers_whose_filter_accepts_it() {
            let shared = shared();
            let wanted = subscribe(&shared, |e| e.method == "A.wanted");
            let other = subscribe(&shared, |e| e.method == "A.other");
            handle_message(r#"{"method":"A.wanted"}"#, &shared);
            assert_eq!(
                (wanted.try_recv().is_ok(), other.try_recv().is_err()),
                (true, true)
            );
        }

        #[test]
        fn an_event_goes_to_every_matching_subscriber() {
            let shared = shared();
            let first = subscribe(&shared, everything);
            let second = subscribe(&shared, everything);
            handle_message(r#"{"method":"A.b"}"#, &shared);
            assert_eq!(
                (first.try_recv().is_ok(), second.try_recv().is_ok()),
                (true, true)
            );
        }

        #[test]
        fn a_subscriber_that_went_away_is_removed_when_an_event_matches_it() {
            let shared = shared();
            drop(subscribe(&shared, everything));
            handle_message(r#"{"method":"A.b"}"#, &shared);
            assert_eq!(subscriber_count(&shared), 0);
        }

        #[test]
        fn a_subscriber_that_went_away_stays_when_the_event_does_not_match_it() {
            let shared = shared();
            drop(subscribe(&shared, |e| e.method == "A.other"));
            handle_message(r#"{"method":"A.b"}"#, &shared);
            assert_eq!(subscriber_count(&shared), 1);
        }
    }
}
