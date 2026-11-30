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
        let (ws, _response) = tungstenite::client(ws_url.trim(), stream)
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
