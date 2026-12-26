//! ネットワーク観測。x.com の GraphQL 応答（`/i/api/graphql/<queryId>/<操作名>`）、新しい画面が使う api.x.com の
//! GraphQL 応答（`/graphql/<queryId>/<操作名>`）、upload.x.com の応答だけを、
//! CDP の Network イベントから集める。読み取りは `watch_documents` で、x.com の HTML に埋め込まれた
//! GraphQL の結果（`embedded`）も、同じ観測として受け取る。
//!
//! - GraphQL の GET の要求は、URL の `variables` に続きの `cursor` があるかどうかだけを真偽で持つ（値は持たない）
//! - 読むのは URL・種類・メソッド・状態コード・loaderId（要求を出した文書の識別子）・応答本文だけ。
//!   要求ヘッダー・Cookie・要求本文（postData）はイベントに含まれていても読まず、保存もしない
//! - GraphQL は操作名（URL パスの最後の要素。queryId は見ない）が許可リストにあるものだけ
//! - 応答本文は `loadingFinished` の後に `Network.getResponseBody` で取る（10MiB まで）
//! - 同じ要求 ID の追跡と判定は `Tracker`（純粋。CDP を使わない）、購読と本文取得は `NetworkObserver`

use std::borrow::Cow;
use std::collections::{HashMap, VecDeque};
use std::time::{Duration, Instant};

use base64::Engine as _;
use serde_json::Value;
use url::Url;

use super::BrowserError;
use super::cancel::CancelSignal;
use super::cdp::Subscription;
use super::embedded;
use super::page::{CdpPage, ResponseBody};

type Result<T> = std::result::Result<T, BrowserError>;

/// GraphQL を出すホスト
pub const GRAPHQL_HOST: &str = "x.com";
/// `data-testid` の無い新しい画面が GraphQL を出すホスト（パスは `/graphql/<queryId>/<操作名>`）
pub const GRAPHQL_API_HOST: &str = "api.x.com";
/// 画像などのアップロード先ホスト
pub const UPLOAD_HOST: &str = "upload.x.com";
/// アップロードの操作名（画像 1 枚あたり、この順に 1 回ずつ出る）
pub const UPLOAD_INIT: &str = "INIT";
pub const UPLOAD_APPEND: &str = "APPEND";
pub const UPLOAD_FINALIZE: &str = "FINALIZE";
/// 動画の処理の状態を取る要求（GET）
pub const UPLOAD_STATUS: &str = "STATUS";
/// 応答本文の上限（バイト。10MiB）
pub const MAX_BODY_BYTES: usize = 10 * 1024 * 1024;

const EVENTS: [&str; 4] = [
    "Network.requestWillBeSent",
    "Network.responseReceived",
    "Network.loadingFinished",
    "Network.loadingFailed",
];

/// 観測する要求の種類
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum RequestKind {
    /// `https://x.com/i/api/graphql/<queryId>/<操作名>` か `https://api.x.com/graphql/<queryId>/<操作名>`
    Graphql,
    /// `https://upload.x.com/...`
    Upload,
    /// `https://x.com/...` のページの HTML。追跡の間だけの種類で、観測には埋め込まれた結果を `Graphql` として出す
    Document,
}

/// 本文を使えなかった理由
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum BodyIssue {
    /// 10MiB を超えた
    TooLarge,
    /// Chrome が本文を返さなかった（破棄済みなど）
    Unavailable,
    /// UTF-8 の JSON として読めなかった
    NotJson,
}

/// 観測結果 1 件
#[derive(Debug, Clone, PartialEq)]
pub struct Observation {
    pub request_id: String,
    pub kind: RequestKind,
    /// GraphQL は操作名、upload は `command` の固定語（INIT・APPEND・FINALIZE・STATUS）。無ければ URL パスの最後の要素
    pub operation: String,
    /// 応答の状態コード（応答が来る前に失敗したら `None`）
    pub status: Option<u16>,
    /// 応答本文（JSON）。読めなければ `None`（理由は `body_issue`）
    pub body: Option<Value>,
    pub body_issue: Option<BodyIssue>,
    /// 続きのページ（`variables` に `cursor` がある）の要求か。GraphQL の GET 以外は URL から分からないので `None`
    pub continuation: Option<bool>,
    /// `loadingFailed` で終わった
    pub failed: bool,
    /// 要求が出たのを見た時刻
    pub requested_at: Instant,
    /// Chrome が示す要求の壁時計（エポック秒）
    pub wall_time: Option<f64>,
}

/// URL が観測対象か判定する。対象なら種類と操作名（GraphQL の許可リストは見ない）
pub fn classify_url(raw: &str) -> Option<(RequestKind, String)> {
    let url = Url::parse(raw).ok()?;
    if url.scheme() != "https" || url.port().is_some() || !url.username().is_empty() {
        return None;
    }
    let host = url.host_str()?.to_ascii_lowercase();
    let mut segments: Vec<&str> = url.path_segments()?.collect();
    if segments.last() == Some(&"") {
        segments.pop();
    }
    if host == GRAPHQL_HOST || host == GRAPHQL_API_HOST {
        let (query_id, operation) = match segments.as_slice() {
            ["i", "api", "graphql", query_id, operation] if host == GRAPHQL_HOST => {
                (query_id, operation)
            }
            ["graphql", query_id, operation] if host == GRAPHQL_API_HOST => (query_id, operation),
            _ => return None,
        };
        return (!query_id.is_empty() && !operation.is_empty())
            .then(|| (RequestKind::Graphql, (*operation).to_string()));
    }
    if host == UPLOAD_HOST {
        // 操作名は `command` の値（INIT・APPEND・FINALIZE・STATUS の固定語だけ。クエリの他の値は読まない）。
        // 画像 1 枚は INIT・APPEND・FINALIZE の 3 要求になるので、枚数と完了は要求の種類で数える
        let command = url
            .query_pairs()
            .find(|(key, _)| key == "command")
            .map(|(_, value)| value.to_ascii_uppercase())
            .and_then(|value| {
                [UPLOAD_INIT, UPLOAD_APPEND, UPLOAD_FINALIZE, UPLOAD_STATUS]
                    .into_iter()
                    .find(|known| *known == value)
            });
        let name = command.unwrap_or_else(|| segments.last().copied().unwrap_or(""));
        return Some((RequestKind::Upload, name.to_string()));
    }
    None
}

/// GraphQL の要求の URL の `variables` に、続きの `cursor` があるか（値は持ち出さない）
fn has_cursor(raw: &str) -> bool {
    Url::parse(raw).is_ok_and(|url| {
        url.query_pairs()
            .find(|(key, _)| key == "variables")
            .and_then(|(_, value)| serde_json::from_str::<Value>(&value).ok())
            .is_some_and(|v| v["cursor"].as_str().is_some_and(|c| !c.is_empty()))
    })
}

/// `Network.getResponseBody` の結果の中身（10MiB 超・base64 の不正は理由を返す）
fn body_bytes(response: &ResponseBody) -> std::result::Result<Cow<'_, [u8]>, BodyIssue> {
    if !response.base64_encoded {
        let bytes = response.body.as_bytes();
        return if bytes.len() > MAX_BODY_BYTES {
            Err(BodyIssue::TooLarge)
        } else {
            Ok(Cow::Borrowed(bytes))
        };
    }
    // base64 は元の 4/3 倍。デコード前に大きさだけ見る
    if response.body.len() / 4 * 3 > MAX_BODY_BYTES + 3 {
        return Err(BodyIssue::TooLarge);
    }
    let bytes = base64::engine::general_purpose::STANDARD
        .decode(response.body.as_bytes())
        .map_err(|_| BodyIssue::NotJson)?;
    if bytes.len() > MAX_BODY_BYTES {
        return Err(BodyIssue::TooLarge);
    }
    Ok(Cow::Owned(bytes))
}

/// `Network.getResponseBody` の結果を JSON に読む（10MiB 超・base64 の不正・JSON でないものは理由つきで `None`）
pub fn parse_body(response: &ResponseBody) -> (Option<Value>, Option<BodyIssue>) {
    match body_bytes(response) {
        Ok(bytes) => match serde_json::from_slice::<Value>(&bytes) {
            Ok(v) => (Some(v), None),
            Err(_) => (None, Some(BodyIssue::NotJson)),
        },
        Err(issue) => (None, Some(issue)),
    }
}

/// 終わったページの HTML（`page`）から、許可した操作の結果を観測にする。
/// HTML 自体が 429 なら、最初の操作の 429 として返す（他の失敗は、ページが自分で取り直す応答を待つ）。
/// 2xx の HTML を読めなければ、その理由を返す
fn document_observations(
    page: &Observation,
    html: Option<&ResponseBody>,
    allowed: &[String],
) -> std::result::Result<Vec<Observation>, BodyIssue> {
    let observation = |operation: String, body: Option<Value>, body_issue| Observation {
        kind: RequestKind::Graphql,
        operation,
        body,
        body_issue,
        continuation: Some(false),
        ..page.clone()
    };
    if page.status == Some(429) {
        return Ok(allowed
            .first()
            .map(|operation| observation(operation.clone(), None, None))
            .into_iter()
            .collect());
    }
    if !page.status.is_some_and(|s| (200..300).contains(&s)) {
        return Ok(Vec::new());
    }
    let bytes = body_bytes(html.ok_or(BodyIssue::Unavailable)?)?;
    let html = std::str::from_utf8(&bytes).map_err(|_| BodyIssue::NotJson)?;
    Ok(embedded::results(html, allowed)
        .into_iter()
        .map(|(operation, json)| {
            let body = json.and_then(|json| serde_json::from_str(&json).ok());
            let issue = body.is_none().then_some(BodyIssue::NotJson);
            observation(operation, body, issue)
        })
        .collect())
}

/// `https://x.com/` のページの URL か（API のパスは含めない）
fn is_page_url(raw: &str) -> bool {
    Url::parse(raw).is_ok_and(|url| {
        url.scheme() == "https"
            && url.port().is_none()
            && url.username().is_empty()
            && url.host_str() == Some(GRAPHQL_HOST)
            && !url.path().starts_with("/i/api/")
    })
}

struct Pending {
    kind: RequestKind,
    operation: String,
    status: Option<u16>,
    continuation: Option<bool>,
    requested_at: Instant,
    wall_time: Option<f64>,
}

impl Pending {
    fn finish(self, request_id: String, failed: bool) -> Observation {
        Observation {
            request_id,
            kind: self.kind,
            operation: self.operation,
            status: self.status,
            body: None,
            body_issue: None,
            continuation: self.continuation,
            failed,
            requested_at: self.requested_at,
            wall_time: self.wall_time,
        }
    }
}

/// `Tracker::on_event` の結果
#[derive(Debug, Clone, PartialEq)]
pub enum Step {
    /// 対象外・途中の段階（何もしない）
    Ignored,
    /// 応答の読み込みが終わった。本文はまだ（呼び出し側が取って入れる）
    Finished(Observation),
    /// 読み込みに失敗した（本文なし）
    Failed(Observation),
}

/// 要求 ID ごとの追跡（CDP を使わない純粋な状態機械）
pub struct Tracker {
    allowed: Vec<String>,
    pending: HashMap<String, Pending>,
    requested: Vec<String>,
    /// upload.x.com への要求を見た数（OPTIONS を除く）
    upload_requests: usize,
    /// x.com のページの HTML も追跡する
    documents: bool,
    /// 観測する文書の loaderId。先頭は直近の遷移先。空なら絞らない
    loaders: Vec<String>,
    /// 遷移先の文書の要求を見た
    loader_arrived: bool,
}

fn request_id(params: &Value) -> Option<&str> {
    params.get("requestId").and_then(Value::as_str)
}

impl Tracker {
    /// `allowed_operations`: 観測する GraphQL の操作名（完全一致）。upload は常に観測する
    pub fn new(allowed_operations: &[&str]) -> Tracker {
        Tracker {
            allowed: allowed_operations
                .iter()
                .map(|s| (*s).to_string())
                .collect(),
            pending: HashMap::new(),
            requested: Vec::new(),
            upload_requests: 0,
            documents: false,
            loaders: Vec::new(),
            loader_arrived: false,
        }
    }

    /// 遷移先の文書の loaderId（`Page.navigate` が返す値）を指定し、以降に処理するイベントから、
    /// 遷移前の文書が出した要求を除く。`None` なら絞らない
    pub fn expect_loader(&mut self, loader: Option<String>) {
        self.loaders = loader.into_iter().collect();
        self.loader_arrived = false;
    }

    /// 今回の観測に含める文書の要求か。遷移先より後に読み込まれた文書の loaderId は、含める側へ足す
    fn accepts_document(&mut self, params: &Value) -> bool {
        let loader = params.get("loaderId").and_then(Value::as_str);
        let Some(loader) = loader.filter(|l| !l.is_empty()) else {
            return true;
        };
        if self.loaders.is_empty() {
            return true;
        }
        if self.loaders.iter().any(|l| l == loader) {
            self.loader_arrived = true;
            return true;
        }
        let later =
            self.loader_arrived && params.get("type").and_then(Value::as_str) == Some("Document");
        if later {
            self.loaders.push(loader.to_string());
        }
        later
    }

    /// `since` より後に出た `operations` の要求で、まだ終わっていないものがあるか
    pub fn awaiting(&self, operations: &[&str], since: Instant) -> bool {
        self.pending
            .values()
            .any(|p| p.requested_at >= since && operations.contains(&p.operation.as_str()))
    }

    /// `since` より後に開いたページの HTML が、まだ通信中か
    pub fn loading_document(&self, since: Instant) -> bool {
        self.pending
            .values()
            .any(|p| p.kind == RequestKind::Document && p.requested_at >= since)
    }

    /// upload.x.com への要求（OPTIONS を除く）を見た数
    pub fn upload_requests_seen(&self) -> usize {
        self.upload_requests
    }

    /// 要求が出たのを見た操作名（完了前のものも含む）
    pub fn has_requested(&self, operation: &str) -> bool {
        self.requested.iter().any(|o| o == operation)
    }

    /// 要求は出たが、まだ終わっていない操作名
    pub fn in_flight(&self) -> Vec<&str> {
        self.pending
            .values()
            .map(|p| p.operation.as_str())
            .collect()
    }

    fn watched(&self, url: &str) -> Option<(RequestKind, String)> {
        let (kind, operation) = classify_url(url)?;
        let ok = kind == RequestKind::Upload || self.allowed.contains(&operation);
        ok.then_some((kind, operation))
    }

    /// CDP の Network イベント 1 件を処理する。`params` からは要求 ID・loaderId・URL・種類・メソッド・状態コード・壁時計だけを読む
    pub fn on_event(&mut self, method: &str, params: &Value, now: Instant) -> Step {
        let Some(id) = request_id(params) else {
            return Step::Ignored;
        };
        match method {
            "Network.requestWillBeSent" => {
                // リダイレクトでは同じ ID で再び届く。新しい URL で判定し直す
                self.pending.remove(id);
                let request = params.get("request");
                let url = request.and_then(|r| r.get("url")).and_then(Value::as_str);
                let verb = request
                    .and_then(|r| r.get("method"))
                    .and_then(Value::as_str);
                if verb == Some("OPTIONS") || !self.accepts_document(params) {
                    return Step::Ignored;
                }
                if url.and_then(classify_url).map(|(kind, _)| kind) == Some(RequestKind::Upload) {
                    self.upload_requests += 1;
                }
                let document = self.documents
                    && params.get("type").and_then(Value::as_str) == Some("Document")
                    && url.is_some_and(is_page_url);
                let watched = if document {
                    Some((RequestKind::Document, String::new()))
                } else {
                    url.and_then(|u| self.watched(u))
                };
                if let Some((kind, operation)) = watched {
                    if kind != RequestKind::Document {
                        self.requested.push(operation.clone());
                    }
                    let continuation = (kind == RequestKind::Graphql && verb == Some("GET"))
                        .then(|| url.is_some_and(has_cursor));
                    self.pending.insert(
                        id.to_string(),
                        Pending {
                            kind,
                            operation,
                            status: None,
                            continuation,
                            requested_at: now,
                            wall_time: params.get("wallTime").and_then(Value::as_f64),
                        },
                    );
                }
                Step::Ignored
            }
            "Network.responseReceived" => {
                if let Some(p) = self.pending.get_mut(id) {
                    p.status = params
                        .get("response")
                        .and_then(|r| r.get("status"))
                        .and_then(Value::as_u64)
                        .and_then(|s| u16::try_from(s).ok());
                }
                Step::Ignored
            }
            "Network.loadingFinished" => match self.pending.remove(id) {
                Some(p) => Step::Finished(p.finish(id.to_string(), false)),
                None => Step::Ignored,
            },
            "Network.loadingFailed" => match self.pending.remove(id) {
                Some(p) => Step::Failed(p.finish(id.to_string(), true)),
                None => Step::Ignored,
            },
            _ => Step::Ignored,
        }
    }
}

/// `pump_queued` の結果
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Drained {
    /// 処理したイベントの数
    pub processed: usize,
    /// 溜まりを空にして終わった（`false` は予算を使い切って、まだ残っているかもしれない）
    pub complete: bool,
}

/// 1 つのタブのネットワークを観測する（購読を持つ。drop で購読をやめる）
pub struct NetworkObserver {
    sub: Subscription,
    tracker: Tracker,
    done: VecDeque<Observation>,
    /// 中身を読めなかった 2xx のページ（操作名は空、本文は理由だけ）
    unread_page: Option<Observation>,
}

impl NetworkObserver {
    /// 購読してから `Network.enable` を送る（取りこぼし防止）。以降の要求だけが対象
    pub fn start(
        page: &CdpPage,
        allowed_operations: &[&str],
        cancel: &CancelSignal,
    ) -> Result<NetworkObserver> {
        let session = page.session_id().to_string();
        let sub = page.client().subscribe(move |e| {
            e.session_id.as_deref() == Some(session.as_str()) && EVENTS.contains(&e.method.as_str())
        });
        page.enable_network(cancel)?;
        Ok(NetworkObserver {
            sub,
            tracker: Tracker::new(allowed_operations),
            done: VecDeque::new(),
            unread_page: None,
        })
    }

    /// これから開く x.com のページの HTML からも、埋め込まれた GraphQL の結果を受け取る（本人確認の後に呼ぶ）
    pub fn watch_documents(&mut self) {
        self.tracker.documents = true;
    }

    /// 遷移の直後、イベントを処理する前に呼ぶ（`Tracker::expect_loader`）
    pub fn expect_loader(&mut self, loader: Option<String>) {
        self.tracker.expect_loader(loader);
    }

    /// `since` より後に出た `operations` の要求が通信中か
    pub fn awaiting(&self, operations: &[&str], since: Instant) -> bool {
        self.tracker.awaiting(operations, since)
    }

    /// `since` より後に開いたページの HTML が、まだ通信中か
    pub fn loading_document(&self, since: Instant) -> bool {
        self.tracker.loading_document(since)
    }

    /// `since` より後に開いた、HTML を読めなかったページの観測（本文は無く、理由だけ）
    pub fn take_unread_page(&mut self, since: Instant) -> Option<Observation> {
        self.unread_page.take().filter(|o| o.requested_at >= since)
    }

    /// 要求が出たのを見た操作名か（応答が来ていなくてもよい）
    pub fn has_requested(&self, operation: &str) -> bool {
        self.tracker.has_requested(operation)
    }

    /// 要求は出たが終わっていない操作名
    pub fn in_flight(&self) -> Vec<&str> {
        self.tracker.in_flight()
    }

    /// 終わった観測を全部取り出す
    pub fn take_done(&mut self) -> Vec<Observation> {
        self.done.drain(..).collect()
    }

    /// upload.x.com への要求（OPTIONS を除く）を見た数。URL は持たない
    pub fn upload_requests_seen(&self) -> usize {
        self.tracker.upload_requests_seen()
    }

    /// 溜まったイベントを、1ms 以内に次が来なくなるまで（または `budget` を使い切るまで）処理する。
    /// `pump` は 1 周 1 件なので、ホーム表示などで溜まった無関係なイベントの後ろにある要求を、これで先に読み出す
    pub fn pump_queued(
        &mut self,
        page: &CdpPage,
        budget: Duration,
        cancel: &CancelSignal,
    ) -> Result<Drained> {
        let deadline = Instant::now() + budget;
        let mut processed = 0usize;
        loop {
            if Instant::now() >= deadline {
                return Ok(Drained {
                    processed,
                    complete: false,
                });
            }
            // `Duration::ZERO` は即時のタイムアウトになるので使わない
            if !self.pump(page, Duration::from_millis(1), cancel)? {
                return Ok(Drained {
                    processed,
                    complete: true,
                });
            }
            processed += 1;
        }
    }

    /// イベントを 1 件まで待って処理する。処理したら `true`、時間切れは `false`
    pub fn pump(
        &mut self,
        page: &CdpPage,
        timeout: Duration,
        cancel: &CancelSignal,
    ) -> Result<bool> {
        let Some(event) = self.sub.recv(timeout, Some(cancel))? else {
            return Ok(false);
        };
        match self
            .tracker
            .on_event(&event.method, &event.params, Instant::now())
        {
            Step::Ignored => {}
            Step::Failed(obs) if obs.kind == RequestKind::Document => {}
            Step::Finished(obs) if obs.kind == RequestKind::Document => {
                let html = match page.get_response_body(&obs.request_id, cancel) {
                    Ok(body) => Some(body),
                    Err(BrowserError::Cancelled) => return Err(BrowserError::Cancelled),
                    Err(_) => None,
                };
                match document_observations(&obs, html.as_ref(), &self.tracker.allowed) {
                    Ok(found) => self.done.extend(found),
                    Err(issue) => {
                        self.unread_page = Some(Observation {
                            body_issue: Some(issue),
                            ..obs
                        });
                    }
                }
            }
            Step::Failed(obs) => self.done.push_back(obs),
            Step::Finished(mut obs) => {
                match page.get_response_body(&obs.request_id, cancel) {
                    Ok(body) => (obs.body, obs.body_issue) = parse_body(&body),
                    Err(BrowserError::Cancelled) => return Err(BrowserError::Cancelled),
                    Err(_) => obs.body_issue = Some(BodyIssue::Unavailable),
                }
                self.done.push_back(obs);
            }
        }
        Ok(true)
    }

    /// `since` より後に出た GraphQL の要求のうち、`operations` のどれかが終わるまで待つ（古い要求・upload は対象外）。
    /// 終わった他の観測は `take_done` で取れるよう残す。時間切れは `None`
    pub fn wait_for(
        &mut self,
        page: &CdpPage,
        operations: &[&str],
        since: Instant,
        timeout: Duration,
        cancel: &CancelSignal,
    ) -> Result<Option<Observation>> {
        let deadline = Instant::now() + timeout;
        loop {
            if let Some(pos) = self.done.iter().position(|o| {
                o.kind == RequestKind::Graphql
                    && o.requested_at >= since
                    && operations.contains(&o.operation.as_str())
            }) {
                return Ok(self.done.remove(pos));
            }
            let left = deadline.saturating_duration_since(Instant::now());
            if left.is_zero() {
                return Ok(None);
            }
            self.pump(page, left, cancel)?;
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn only_a_get_with_a_cursor_is_a_continuation() {
        let query = |variables: &str| {
            let mut url = Url::parse(&format!("{GRAPHQL}/q/Timeline")).unwrap();
            url.query_pairs_mut().append_pair("variables", variables);
            url.to_string()
        };
        let plain = format!("{GRAPHQL}/q/Timeline");
        let next = query(r#"{"count":20,"cursor":"abc"}"#);
        let cases = [
            (next.as_str(), "GET", Some(true)),
            (&query(r#"{"count":20}"#), "GET", Some(false)),
            (&query(r#"{"cursor":""}"#), "GET", Some(false)),
            (&query("not json"), "GET", Some(false)),
            (&plain, "GET", Some(false)),
            (&next, "POST", None),
        ];
        for (url, verb, expected) in cases {
            let now = Instant::now();
            let mut tracker = Tracker::new(&["Timeline"]);
            tracker.on_event(
                "Network.requestWillBeSent",
                &will_be_sent("r", url, verb),
                now,
            );
            let step = tracker.on_event("Network.loadingFinished", &json!({"requestId": "r"}), now);
            let Step::Finished(obs) = step else {
                panic!("{url} {verb}: {step:?}");
            };
            assert_eq!(obs.continuation, expected, "{url} {verb}");
        }
    }

    const GRAPHQL: &str = "https://x.com/i/api/graphql";
    const UPLOAD: &str = "https://upload.x.com/i/media/upload.json";

    fn will_be_sent(id: &str, url: &str, method: &str) -> Value {
        json!({"requestId": id, "wallTime": 1700000000.5, "request": {"url": url, "method": method,
            "headers": {"Cookie": "must-not-be-read"}, "postData": "must-not-be-read"}})
    }

    fn id_only(id: &str) -> Value {
        json!({ "requestId": id })
    }

    /// 要求 `id` を `url` へ POST で出した直後の追跡器
    fn tracker_after_request(allowed: &[&str], id: &str, url: &str, now: Instant) -> Tracker {
        let mut tracker = Tracker::new(allowed);
        tracker.on_event(
            "Network.requestWillBeSent",
            &will_be_sent(id, url, "POST"),
            now,
        );
        tracker
    }

    fn graphql_create_tweet() -> String {
        format!("{GRAPHQL}/Q1/CreateTweet")
    }

    fn finished(step: Step) -> Observation {
        match step {
            Step::Finished(obs) => obs,
            other => panic!("finished expected: {other:?}"),
        }
    }

    #[test]
    fn upload_requests_are_counted_by_request_not_by_options_or_other_hosts() {
        let now = Instant::now();
        let mut tracker = Tracker::new(&[]);
        for (id, url, method) in [
            ("1", UPLOAD, "POST"),
            ("2", UPLOAD, "OPTIONS"),
            ("3", "https://pbs.twimg.com/media/a.jpg", "GET"),
            ("4", &graphql_create_tweet(), "POST"),
            ("5", UPLOAD, "POST"),
        ] {
            tracker.on_event(
                "Network.requestWillBeSent",
                &will_be_sent(id, url, method),
                now,
            );
        }
        assert_eq!(tracker.upload_requests_seen(), 2);
    }

    mod classify_url {
        use super::*;

        fn graphql(operation: &str) -> Option<(RequestKind, String)> {
            Some((RequestKind::Graphql, operation.to_string()))
        }

        fn upload(operation: &str) -> Option<(RequestKind, String)> {
            Some((RequestKind::Upload, operation.to_string()))
        }

        #[test]
        fn a_graphql_operation() {
            assert_eq!(
                classify_url(&format!("{GRAPHQL}/AbC123/CreateTweet")),
                graphql("CreateTweet")
            );
        }

        #[test]
        fn a_graphql_operation_on_the_api_host() {
            assert_eq!(
                classify_url("https://api.x.com/graphql/Q1/UserOriginalsTimeline?variables=x"),
                graphql("UserOriginalsTimeline")
            );
        }

        #[test]
        fn a_graphql_path_of_the_other_host() {
            for url in [
                "https://api.x.com/i/api/graphql/Q1/CreateTweet",
                "https://x.com/graphql/Q1/CreateTweet",
            ] {
                assert_eq!(classify_url(url), None, "{url}");
            }
        }

        #[test]
        fn a_graphql_operation_with_a_query_string() {
            let url = format!("{GRAPHQL}/AbC123/SearchTimeline?variables=%7B%7D");
            assert_eq!(classify_url(&url), graphql("SearchTimeline"));
        }

        #[test]
        fn a_graphql_operation_with_a_trailing_slash() {
            let url = format!("{GRAPHQL}/AbC123/CreateTweet/");
            assert_eq!(classify_url(&url), graphql("CreateTweet"));
        }

        #[test]
        fn a_graphql_path_without_an_operation() {
            assert_eq!(classify_url(&format!("{GRAPHQL}/OnlyOne")), None);
        }

        #[test]
        fn a_graphql_path_with_an_empty_query_id() {
            assert_eq!(classify_url(&format!("{GRAPHQL}//CreateTweet")), None);
        }

        #[test]
        fn a_graphql_path_with_an_extra_segment() {
            assert_eq!(classify_url(&format!("{GRAPHQL}/q/Op/extra")), None);
        }

        #[test]
        fn a_path_outside_graphql_on_the_graphql_host() {
            assert_eq!(
                classify_url("https://x.com/i/api/2/search/adaptive.json"),
                None
            );
        }

        #[test]
        fn a_page_url_on_the_graphql_host() {
            assert_eq!(classify_url("https://x.com/home"), None);
        }

        #[test]
        fn an_upload_with_a_known_command() {
            assert_eq!(
                classify_url(&format!("{UPLOAD}?command=INIT")),
                upload("INIT")
            );
        }

        #[test]
        fn an_upload_command_in_lower_case() {
            let url = format!("{UPLOAD}?command=finalize&media_id=1");
            assert_eq!(classify_url(&url), upload("FINALIZE"));
        }

        #[test]
        fn an_upload_status_command() {
            assert_eq!(
                classify_url(&format!("{UPLOAD}?command=STATUS")),
                upload("STATUS")
            );
        }

        #[test]
        fn an_upload_with_an_unknown_command() {
            assert_eq!(
                classify_url(&format!("{UPLOAD}?command=evil")),
                upload("upload.json")
            );
        }

        #[test]
        fn an_upload_without_a_command() {
            assert_eq!(classify_url(UPLOAD), upload("upload.json"));
        }

        #[test]
        fn an_upload_at_the_root_path() {
            assert_eq!(classify_url("https://upload.x.com/"), upload(""));
        }

        #[test]
        fn a_plain_http_url() {
            assert_eq!(
                classify_url("http://x.com/i/api/graphql/q/CreateTweet"),
                None
            );
        }

        #[test]
        fn an_explicit_port() {
            assert_eq!(
                classify_url("https://x.com:8443/i/api/graphql/q/CreateTweet"),
                None
            );
        }

        #[test]
        fn embedded_credentials() {
            assert_eq!(
                classify_url("https://user@x.com/i/api/graphql/q/CreateTweet"),
                None
            );
        }

        #[test]
        fn a_subdomain_of_the_graphql_host() {
            assert_eq!(
                classify_url("https://evil.x.com/i/api/graphql/q/CreateTweet"),
                None
            );
        }

        #[test]
        fn the_graphql_host_as_a_prefix_of_another_domain() {
            assert_eq!(
                classify_url("https://x.com.evil.test/i/api/graphql/q/CreateTweet"),
                None
            );
        }

        #[test]
        fn another_site() {
            assert_eq!(
                classify_url("https://twitter.com/i/api/graphql/q/CreateTweet"),
                None
            );
        }

        #[test]
        fn text_that_is_not_a_url() {
            assert_eq!(classify_url("not a url"), None);
        }

        #[test]
        fn a_host_written_in_upper_case() {
            assert_eq!(
                classify_url("https://X.COM/i/api/graphql/Q/CreateTweet"),
                graphql("CreateTweet")
            );
        }
    }

    mod parse_body {
        use super::*;

        fn plain(body: &str) -> ResponseBody {
            ResponseBody {
                body: body.to_string(),
                base64_encoded: false,
            }
        }

        fn base64_of(bytes: &[u8]) -> ResponseBody {
            ResponseBody {
                body: base64::engine::general_purpose::STANDARD.encode(bytes),
                base64_encoded: true,
            }
        }

        #[test]
        fn a_plain_json_body() {
            assert_eq!(
                parse_body(&plain(r#"{"data":{"x":1}}"#)),
                (Some(json!({"data": {"x": 1}})), None)
            );
        }

        #[test]
        fn a_base64_json_body() {
            assert_eq!(
                parse_body(&base64_of(br#"{"a":true}"#)),
                (Some(json!({"a": true})), None)
            );
        }

        #[test]
        fn a_plain_body_that_is_not_json() {
            assert_eq!(
                parse_body(&plain("<html>")),
                (None, Some(BodyIssue::NotJson))
            );
        }

        #[test]
        fn an_empty_body() {
            assert_eq!(parse_body(&plain("")), (None, Some(BodyIssue::NotJson)));
        }

        #[test]
        fn a_base64_body_with_invalid_characters() {
            let body = ResponseBody {
                body: "!!!".into(),
                base64_encoded: true,
            };
            assert_eq!(parse_body(&body), (None, Some(BodyIssue::NotJson)));
        }

        #[test]
        fn a_base64_body_that_decodes_to_bytes_that_are_not_json() {
            assert_eq!(
                parse_body(&base64_of(&[0xff, 0xfe, 0x00])),
                (None, Some(BodyIssue::NotJson))
            );
        }

        #[test]
        fn a_plain_body_of_exactly_the_limit() {
            let body = format!("{}1", " ".repeat(MAX_BODY_BYTES - 1));
            assert_eq!(parse_body(&plain(&body)), (Some(json!(1)), None));
        }

        #[test]
        fn a_plain_body_one_byte_over_the_limit() {
            let body = format!("{}1", " ".repeat(MAX_BODY_BYTES));
            assert_eq!(parse_body(&plain(&body)), (None, Some(BodyIssue::TooLarge)));
        }

        #[test]
        fn a_base64_body_of_exactly_the_limit() {
            let mut bytes = vec![b' '; MAX_BODY_BYTES - 1];
            bytes.push(b'1');
            assert_eq!(parse_body(&base64_of(&bytes)), (Some(json!(1)), None));
        }

        #[test]
        fn a_base64_body_that_decodes_to_one_byte_over_the_limit() {
            let bytes = vec![b' '; MAX_BODY_BYTES + 1];
            assert_eq!(
                parse_body(&base64_of(&bytes)),
                (None, Some(BodyIssue::TooLarge))
            );
        }

        #[test]
        fn a_base64_body_too_long_to_decode() {
            let body = ResponseBody {
                body: "A".repeat(MAX_BODY_BYTES / 3 * 4 + 16),
                base64_encoded: true,
            };
            assert_eq!(parse_body(&body), (None, Some(BodyIssue::TooLarge)));
        }
    }

    mod on_event {
        use super::*;

        #[test]
        fn a_request_to_an_allowed_operation_is_pending_and_not_yet_an_observation() {
            let now = Instant::now();
            let mut tracker = Tracker::new(&["CreateTweet"]);
            let step = tracker.on_event(
                "Network.requestWillBeSent",
                &will_be_sent("r1", &graphql_create_tweet(), "POST"),
                now,
            );
            assert_eq!(step, Step::Ignored);
            assert_eq!(tracker.in_flight(), vec!["CreateTweet"]);
        }

        #[test]
        fn a_request_is_remembered_as_requested() {
            let tracker = tracker_after_request(
                &["CreateTweet"],
                "r1",
                &graphql_create_tweet(),
                Instant::now(),
            );
            assert!(tracker.has_requested("CreateTweet"));
        }

        #[test]
        fn a_finished_request_carries_the_status_and_wall_time_from_the_events() {
            let now = Instant::now();
            let mut tracker =
                tracker_after_request(&["CreateTweet"], "r1", &graphql_create_tweet(), now);
            tracker.on_event(
                "Network.responseReceived",
                &json!({"requestId": "r1", "response": {"status": 200}}),
                now,
            );
            let step = tracker.on_event("Network.loadingFinished", &id_only("r1"), now);
            assert_eq!(
                step,
                Step::Finished(Observation {
                    request_id: "r1".to_string(),
                    kind: RequestKind::Graphql,
                    operation: "CreateTweet".to_string(),
                    status: Some(200),
                    body: None,
                    body_issue: None,
                    continuation: None,
                    failed: false,
                    requested_at: now,
                    wall_time: Some(1700000000.5),
                })
            );
        }

        #[test]
        fn a_finished_request_is_no_longer_in_flight() {
            let now = Instant::now();
            let mut tracker =
                tracker_after_request(&["CreateTweet"], "r1", &graphql_create_tweet(), now);
            tracker.on_event("Network.loadingFinished", &id_only("r1"), now);
            assert_eq!(tracker.in_flight(), Vec::<&str>::new());
        }

        #[test]
        fn a_finished_request_is_remembered_as_requested() {
            let now = Instant::now();
            let mut tracker =
                tracker_after_request(&["CreateTweet"], "r1", &graphql_create_tweet(), now);
            tracker.on_event("Network.loadingFinished", &id_only("r1"), now);
            assert!(tracker.has_requested("CreateTweet"));
        }

        #[test]
        fn a_second_finish_for_the_same_id() {
            let now = Instant::now();
            let mut tracker =
                tracker_after_request(&["CreateTweet"], "r1", &graphql_create_tweet(), now);
            tracker.on_event("Network.loadingFinished", &id_only("r1"), now);
            let step = tracker.on_event("Network.loadingFinished", &id_only("r1"), now);
            assert_eq!(step, Step::Ignored);
        }

        #[test]
        fn a_finish_without_a_request() {
            let step = Tracker::new(&["CreateTweet"]).on_event(
                "Network.loadingFinished",
                &id_only("unknown"),
                Instant::now(),
            );
            assert_eq!(step, Step::Ignored);
        }

        #[test]
        fn a_finish_before_any_response_has_no_status() {
            let now = Instant::now();
            let mut tracker =
                tracker_after_request(&["CreateTweet"], "r1", &graphql_create_tweet(), now);
            let obs = finished(tracker.on_event("Network.loadingFinished", &id_only("r1"), now));
            assert_eq!(obs.status, None);
        }

        #[test]
        fn a_status_that_does_not_fit_in_sixteen_bits() {
            let now = Instant::now();
            let mut tracker =
                tracker_after_request(&["CreateTweet"], "r1", &graphql_create_tweet(), now);
            tracker.on_event(
                "Network.responseReceived",
                &json!({"requestId": "r1", "response": {"status": 70000}}),
                now,
            );
            let obs = finished(tracker.on_event("Network.loadingFinished", &id_only("r1"), now));
            assert_eq!(obs.status, None);
        }

        #[test]
        fn a_response_for_an_unknown_id_is_ignored() {
            let now = Instant::now();
            let mut tracker = Tracker::new(&["CreateTweet"]);
            let step = tracker.on_event(
                "Network.responseReceived",
                &json!({"requestId": "unknown", "response": {"status": 200}}),
                now,
            );
            assert_eq!(step, Step::Ignored);
        }

        #[test]
        fn a_failed_request_has_no_status_and_is_marked_failed() {
            let now = Instant::now();
            let mut tracker =
                tracker_after_request(&["CreateTweet"], "f", &graphql_create_tweet(), now);
            let step = tracker.on_event(
                "Network.loadingFailed",
                &json!({"requestId": "f", "errorText": "net::ERR_X"}),
                now,
            );
            assert_eq!(
                step,
                Step::Failed(Observation {
                    request_id: "f".to_string(),
                    kind: RequestKind::Graphql,
                    operation: "CreateTweet".to_string(),
                    status: None,
                    body: None,
                    body_issue: None,
                    continuation: None,
                    failed: true,
                    requested_at: now,
                    wall_time: Some(1700000000.5),
                })
            );
        }

        #[test]
        fn a_failure_without_a_request() {
            let step = Tracker::new(&["CreateTweet"]).on_event(
                "Network.loadingFailed",
                &id_only("unknown"),
                Instant::now(),
            );
            assert_eq!(step, Step::Ignored);
        }

        #[test]
        fn a_preflight_request_is_not_tracked() {
            let mut tracker = Tracker::new(&["CreateTweet"]);
            tracker.on_event(
                "Network.requestWillBeSent",
                &will_be_sent("p", &graphql_create_tweet(), "OPTIONS"),
                Instant::now(),
            );
            assert!(!tracker.has_requested("CreateTweet"));
        }

        #[test]
        fn an_operation_outside_the_allow_list() {
            let mut tracker = Tracker::new(&["SearchTimeline"]);
            tracker.on_event(
                "Network.requestWillBeSent",
                &will_be_sent("a", &format!("{GRAPHQL}/Q/UserByScreenName"), "GET"),
                Instant::now(),
            );
            assert_eq!(tracker.in_flight(), Vec::<&str>::new());
        }

        #[test]
        fn a_url_that_is_not_graphql() {
            let mut tracker = Tracker::new(&["SearchTimeline"]);
            tracker.on_event(
                "Network.requestWillBeSent",
                &will_be_sent("b", "https://x.com/home", "GET"),
                Instant::now(),
            );
            assert_eq!(tracker.in_flight(), Vec::<&str>::new());
        }

        #[test]
        fn an_allowed_operation_name_on_another_host() {
            let mut tracker = Tracker::new(&["SearchTimeline"]);
            tracker.on_event(
                "Network.requestWillBeSent",
                &will_be_sent(
                    "c",
                    "https://example.com/i/api/graphql/Q/SearchTimeline",
                    "GET",
                ),
                Instant::now(),
            );
            assert_eq!(tracker.in_flight(), Vec::<&str>::new());
        }

        #[test]
        fn an_allowed_operation_with_a_new_query_id() {
            let mut tracker = Tracker::new(&["SearchTimeline"]);
            tracker.on_event(
                "Network.requestWillBeSent",
                &will_be_sent("d", &format!("{GRAPHQL}/NEWID/SearchTimeline"), "GET"),
                Instant::now(),
            );
            assert_eq!(tracker.in_flight(), vec!["SearchTimeline"]);
        }

        #[test]
        fn an_upload_is_tracked_even_when_the_allow_list_is_empty() {
            let mut tracker = Tracker::new(&[]);
            tracker.on_event(
                "Network.requestWillBeSent",
                &will_be_sent("e", UPLOAD, "POST"),
                Instant::now(),
            );
            assert_eq!(tracker.in_flight(), vec!["upload.json"]);
        }

        #[test]
        fn a_redirect_to_a_url_that_is_not_watched_drops_the_request() {
            let now = Instant::now();
            let mut tracker =
                tracker_after_request(&["CreateTweet"], "r", &graphql_create_tweet(), now);
            tracker.on_event(
                "Network.requestWillBeSent",
                &will_be_sent("r", "https://x.com/login", "GET"),
                now,
            );
            let step = tracker.on_event("Network.loadingFinished", &id_only("r"), now);
            assert_eq!(step, Step::Ignored);
        }

        #[test]
        fn a_page_is_tracked_only_after_documents_are_watched() {
            let mut tracker = Tracker::new(&["SearchByRawQuery"]);
            let mut in_flight = |documents: bool, kind: &str, url: &str| {
                tracker.documents = documents;
                let mut event = will_be_sent("d", url, "GET");
                event["type"] = json!(kind);
                tracker.on_event("Network.requestWillBeSent", &event, Instant::now());
                tracker.in_flight().len()
            };
            assert_eq!(in_flight(true, "Document", "https://x.com/search?q=a"), 1);
            for (documents, kind, url) in [
                (false, "Document", "https://x.com/search?q=a"),
                (true, "Fetch", "https://x.com/search?q=a"),
                (true, "Document", "https://evil.test/search"),
                (true, "Document", "http://x.com/search"),
                (true, "Document", "https://x.com/i/api/2/x.json"),
            ] {
                assert_eq!(
                    in_flight(documents, kind, url),
                    0,
                    "{documents} {kind} {url}"
                );
            }
        }

        fn page_results(
            status: u16,
            html: Option<&str>,
        ) -> std::result::Result<Vec<Observation>, BodyIssue> {
            let mut page = Tracker::new(&[]);
            page.documents = true;
            let mut sent = will_be_sent("d", "https://x.com/search", "GET");
            sent["type"] = json!("Document");
            page.on_event("Network.requestWillBeSent", &sent, Instant::now());
            let Step::Finished(mut page) =
                page.on_event("Network.loadingFinished", &id_only("d"), Instant::now())
            else {
                panic!("the page was not tracked");
            };
            page.status = Some(status);
            let html = html.map(|body| ResponseBody {
                body: body.to_string(),
                base64_encoded: false,
            });
            document_observations(&page, html.as_ref(), &["SearchByRawQuery".to_string()])
        }

        fn embedded_page(value: &str) -> String {
            format!(
                r#"<script>[{{kind:0,requestId:1,key:"k",name:"SearchByRawQuery"}},{{kind:1,requestId:1,key:"k",result:$R[1]={{kind:0,value:"{value}"}}}}]</script>"#
            )
        }

        #[test]
        fn an_embedded_result_becomes_a_graphql_observation() {
            let found = page_results(200, Some(&embedded_page("{}"))).unwrap();
            assert_eq!(found.len(), 1);
            assert_eq!(found[0].kind, RequestKind::Graphql);
            assert_eq!(found[0].operation, "SearchByRawQuery");
            assert_eq!(found[0].body, Some(json!({})));
        }

        #[test]
        fn an_embedded_result_that_is_not_json_keeps_only_the_reason() {
            let found = page_results(200, Some(&embedded_page("oops"))).unwrap();
            assert_eq!(found.len(), 1);
            assert_eq!(
                (&found[0].body, found[0].body_issue),
                (&None, Some(BodyIssue::NotJson))
            );
        }

        #[test]
        fn a_page_that_cannot_be_read() {
            assert_eq!(page_results(200, None).unwrap_err(), BodyIssue::Unavailable);
            let large = " ".repeat(MAX_BODY_BYTES + 1);
            assert_eq!(
                page_results(200, Some(&large)).unwrap_err(),
                BodyIssue::TooLarge
            );
        }

        #[test]
        fn a_failed_page_is_reported_only_when_it_is_a_rate_limit() {
            let limited = page_results(429, None).unwrap();
            assert_eq!((limited.len(), limited[0].status), (1, Some(429)));
            assert!(page_results(500, None).unwrap().is_empty());
        }

        #[test]
        fn requests_of_the_document_before_the_navigation_are_left_out() {
            let mut tracker = Tracker::new(&["SearchTimeline"]);
            tracker.expect_loader(Some("new".into()));
            let mut in_flight = |id: &str, loader: Option<&str>, kind: &str| {
                let url = format!("{GRAPHQL}/Q/SearchTimeline");
                let mut event = will_be_sent(id, &url, "GET");
                event["type"] = json!(kind);
                if let Some(loader) = loader {
                    event["loaderId"] = json!(loader);
                }
                tracker.on_event("Network.requestWillBeSent", &event, Instant::now());
                tracker.in_flight().len()
            };
            // 遷移先の文書より前は、古い文書の要求（Document を含む）を除く
            assert_eq!(in_flight("1", Some("old"), "Fetch"), 0);
            assert_eq!(in_flight("2", Some("frame"), "Document"), 0);
            assert_eq!(in_flight("3", Some("new"), "Fetch"), 1);
            assert_eq!(in_flight("4", Some("old"), "Fetch"), 1);
            // loaderId の無い要求と、遷移先の後に読み込み直した文書の要求は含める
            assert_eq!(in_flight("5", None, "Fetch"), 2);
            assert_eq!(in_flight("6", Some("next"), "Document"), 3);
            assert_eq!(in_flight("7", Some("next"), "Fetch"), 4);
        }

        #[test]
        fn an_event_without_a_request_id() {
            let step = Tracker::new(&["CreateTweet"]).on_event(
                "Network.requestWillBeSent",
                &json!({"request": {"url": graphql_create_tweet(), "method": "POST"}}),
                Instant::now(),
            );
            assert_eq!(step, Step::Ignored);
        }

        #[test]
        fn an_event_method_that_is_not_a_network_stage() {
            let now = Instant::now();
            let mut tracker =
                tracker_after_request(&["CreateTweet"], "r1", &graphql_create_tweet(), now);
            let step = tracker.on_event("Network.dataReceived", &id_only("r1"), now);
            assert_eq!(step, Step::Ignored);
        }

        #[test]
        fn a_request_event_without_a_url() {
            let mut tracker = Tracker::new(&["CreateTweet"]);
            tracker.on_event(
                "Network.requestWillBeSent",
                &json!({"requestId": "r", "request": {"method": "POST"}}),
                Instant::now(),
            );
            assert_eq!(tracker.in_flight(), Vec::<&str>::new());
        }
    }
}
