//! ネットワーク観測。x.com の GraphQL 応答（`/i/api/graphql/<queryId>/<操作名>`）と upload.x.com の応答だけを、
//! CDP の Network イベントから集める。
//!
//! - 読むのは URL・メソッド・状態コード・応答本文だけ。要求ヘッダー・Cookie・要求本文（postData）は
//!   イベントに含まれていても読まず、保存もしない
//! - GraphQL は操作名（URL パスの最後の要素。queryId は見ない）が許可リストにあるものだけ
//! - 応答本文は `loadingFinished` の後に `Network.getResponseBody` で取る（10MiB まで）
//! - 同じ要求 ID の追跡と判定は `Tracker`（純粋。CDP を使わない）、購読と本文取得は `NetworkObserver`

use std::collections::{HashMap, VecDeque};
use std::time::{Duration, Instant};

use base64::Engine as _;
use serde_json::Value;
use url::Url;

use super::BrowserError;
use super::cancel::CancelSignal;
use super::cdp::Subscription;
use super::page::{CdpPage, ResponseBody};

type Result<T> = std::result::Result<T, BrowserError>;

/// GraphQL を出すホスト
pub const GRAPHQL_HOST: &str = "x.com";
/// 画像などのアップロード先ホスト
pub const UPLOAD_HOST: &str = "upload.x.com";
/// アップロードの操作名（画像 1 枚あたり、この順に 1 回ずつ出る）
pub const UPLOAD_INIT: &str = "INIT";
pub const UPLOAD_APPEND: &str = "APPEND";
pub const UPLOAD_FINALIZE: &str = "FINALIZE";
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
    /// `https://x.com/i/api/graphql/<queryId>/<操作名>`
    Graphql,
    /// `https://upload.x.com/...`
    Upload,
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
    if host == GRAPHQL_HOST {
        return match segments.as_slice() {
            ["i", "api", "graphql", query_id, operation]
                if !query_id.is_empty() && !operation.is_empty() =>
            {
                Some((RequestKind::Graphql, (*operation).to_string()))
            }
            _ => None,
        };
    }
    if host == UPLOAD_HOST {
        // 操作名は `command` の値（INIT・APPEND・FINALIZE・STATUS の固定語だけ。クエリの他の値は読まない）。
        // 画像 1 枚は INIT・APPEND・FINALIZE の 3 要求になるので、枚数と完了は要求の種類で数える
        let command = url
            .query_pairs()
            .find(|(key, _)| key == "command")
            .map(|(_, value)| value.to_ascii_uppercase())
            .and_then(|value| {
                [UPLOAD_INIT, UPLOAD_APPEND, UPLOAD_FINALIZE, "STATUS"]
                    .into_iter()
                    .find(|known| *known == value)
            });
        let name = command.unwrap_or_else(|| segments.last().copied().unwrap_or(""));
        return Some((RequestKind::Upload, name.to_string()));
    }
    None
}

/// `Network.getResponseBody` の結果を JSON に読む（10MiB 超・base64 の不正・JSON でないものは理由つきで `None`）
pub fn parse_body(response: &ResponseBody) -> (Option<Value>, Option<BodyIssue>) {
    let parsed = if response.base64_encoded {
        // base64 は元の 4/3 倍。デコード前に大きさだけ見る
        if response.body.len() / 4 * 3 > MAX_BODY_BYTES + 3 {
            return (None, Some(BodyIssue::TooLarge));
        }
        let Ok(bytes) = base64::engine::general_purpose::STANDARD.decode(response.body.as_bytes())
        else {
            return (None, Some(BodyIssue::NotJson));
        };
        if bytes.len() > MAX_BODY_BYTES {
            return (None, Some(BodyIssue::TooLarge));
        }
        serde_json::from_slice::<Value>(&bytes)
    } else {
        if response.body.len() > MAX_BODY_BYTES {
            return (None, Some(BodyIssue::TooLarge));
        }
        serde_json::from_str::<Value>(&response.body)
    };
    match parsed {
        Ok(v) => (Some(v), None),
        Err(_) => (None, Some(BodyIssue::NotJson)),
    }
}

struct Pending {
    kind: RequestKind,
    operation: String,
    status: Option<u16>,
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
        }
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

    /// CDP の Network イベント 1 件を処理する。`params` からは要求 ID・URL・メソッド・状態コード・壁時計だけを読む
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
                if verb == Some("OPTIONS") {
                    return Step::Ignored;
                }
                if let Some((kind, operation)) = url.and_then(|u| self.watched(u)) {
                    self.requested.push(operation.clone());
                    self.pending.insert(
                        id.to_string(),
                        Pending {
                            kind,
                            operation,
                            status: None,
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

/// 1 つのタブのネットワークを観測する（購読を持つ。drop で購読をやめる）
pub struct NetworkObserver {
    sub: Subscription,
    tracker: Tracker,
    done: VecDeque<Observation>,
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
        })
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

    fn will_be_sent(id: &str, url: &str, method: &str) -> Value {
        json!({"requestId": id, "wallTime": 1700000000.5, "request": {"url": url, "method": method,
            "headers": {"Cookie": "must-not-be-read"}, "postData": "must-not-be-read"}})
    }

    #[test]
    fn classify_accepts_only_graphql_and_upload() {
        assert_eq!(
            classify_url("https://x.com/i/api/graphql/AbC123/CreateTweet"),
            Some((RequestKind::Graphql, "CreateTweet".to_string()))
        );
        assert_eq!(
            classify_url("https://x.com/i/api/graphql/AbC123/SearchTimeline?variables=%7B%7D"),
            Some((RequestKind::Graphql, "SearchTimeline".to_string()))
        );
        assert_eq!(
            classify_url("https://upload.x.com/i/media/upload.json?command=INIT"),
            Some((RequestKind::Upload, "INIT".to_string()))
        );
        assert_eq!(
            classify_url("https://upload.x.com/i/media/upload.json?command=finalize&media_id=1"),
            Some((RequestKind::Upload, "FINALIZE".to_string()))
        );
        assert_eq!(
            classify_url("https://upload.x.com/i/media/upload.json?command=evil"),
            Some((RequestKind::Upload, "upload.json".to_string()))
        );
        for no in [
            "https://x.com/home",
            "https://x.com/i/api/graphql/OnlyOne",
            "https://x.com/i/api/graphql/q/Op/extra",
            "https://x.com/i/api/2/search/adaptive.json",
            "http://x.com/i/api/graphql/q/CreateTweet",
            "https://x.com:8443/i/api/graphql/q/CreateTweet",
            "https://evil.x.com/i/api/graphql/q/CreateTweet",
            "https://x.com.evil.test/i/api/graphql/q/CreateTweet",
            "https://api.x.com/i/api/graphql/q/CreateTweet",
            "https://twitter.com/i/api/graphql/q/CreateTweet",
            "not a url",
        ] {
            assert_eq!(classify_url(no), None, "{no}");
        }
    }

    #[test]
    fn tracker_follows_a_request_to_completion_without_reading_secrets() {
        let now = Instant::now();
        let mut t = Tracker::new(&["CreateTweet"]);
        let url = "https://x.com/i/api/graphql/Q1/CreateTweet";
        assert_eq!(
            t.on_event(
                "Network.requestWillBeSent",
                &will_be_sent("r1", url, "POST"),
                now
            ),
            Step::Ignored
        );
        assert!(t.has_requested("CreateTweet"));
        assert_eq!(t.in_flight(), vec!["CreateTweet"]);
        t.on_event(
            "Network.responseReceived",
            &json!({"requestId": "r1", "response": {"status": 200}}),
            now,
        );
        let Step::Finished(obs) =
            t.on_event("Network.loadingFinished", &json!({"requestId": "r1"}), now)
        else {
            panic!("finished expected");
        };
        assert_eq!(obs.operation, "CreateTweet");
        assert_eq!(obs.status, Some(200));
        assert!(!obs.failed);
        assert_eq!(obs.wall_time, Some(1700000000.5));
        assert!(t.in_flight().is_empty());
        // 終わった ID の再通知は無視
        assert_eq!(
            t.on_event("Network.loadingFinished", &json!({"requestId": "r1"}), now),
            Step::Ignored
        );
    }

    #[test]
    fn tracker_filters_by_operation_name_not_query_id() {
        let now = Instant::now();
        let mut t = Tracker::new(&["SearchTimeline"]);
        for (id, url) in [
            ("a", "https://x.com/i/api/graphql/Q/UserByScreenName"),
            ("b", "https://x.com/home"),
            ("c", "https://example.com/i/api/graphql/Q/SearchTimeline"),
        ] {
            t.on_event(
                "Network.requestWillBeSent",
                &will_be_sent(id, url, "GET"),
                now,
            );
            assert!(
                matches!(
                    t.on_event("Network.loadingFinished", &json!({"requestId": id}), now),
                    Step::Ignored
                ),
                "{url}"
            );
        }
        // queryId が変わっても、許可した操作名なら観測する
        t.on_event(
            "Network.requestWillBeSent",
            &will_be_sent(
                "d",
                "https://x.com/i/api/graphql/NEWID/SearchTimeline",
                "GET",
            ),
            now,
        );
        assert!(matches!(
            t.on_event("Network.loadingFinished", &json!({"requestId": "d"}), now),
            Step::Finished(_)
        ));
        // upload は許可リストに関係なく観測する
        t.on_event(
            "Network.requestWillBeSent",
            &will_be_sent("e", "https://upload.x.com/i/media/upload.json", "POST"),
            now,
        );
        assert!(matches!(
            t.on_event("Network.loadingFinished", &json!({"requestId": "e"}), now),
            Step::Finished(_)
        ));
    }

    #[test]
    fn tracker_reports_failures_and_skips_preflight() {
        let now = Instant::now();
        let mut t = Tracker::new(&["CreateTweet"]);
        let url = "https://x.com/i/api/graphql/Q/CreateTweet";
        t.on_event(
            "Network.requestWillBeSent",
            &will_be_sent("p", url, "OPTIONS"),
            now,
        );
        assert!(!t.has_requested("CreateTweet"));
        t.on_event(
            "Network.requestWillBeSent",
            &will_be_sent("f", url, "POST"),
            now,
        );
        let Step::Failed(obs) = t.on_event(
            "Network.loadingFailed",
            &json!({"requestId": "f", "errorText": "net::ERR_X"}),
            now,
        ) else {
            panic!("failed expected");
        };
        assert!(obs.failed);
        assert_eq!(obs.status, None);
    }

    #[test]
    fn redirect_reclassifies_the_same_request_id() {
        let now = Instant::now();
        let mut t = Tracker::new(&["CreateTweet"]);
        t.on_event(
            "Network.requestWillBeSent",
            &will_be_sent("r", "https://x.com/i/api/graphql/Q/CreateTweet", "POST"),
            now,
        );
        t.on_event(
            "Network.requestWillBeSent",
            &will_be_sent("r", "https://x.com/login", "GET"),
            now,
        );
        assert!(matches!(
            t.on_event("Network.loadingFinished", &json!({"requestId": "r"}), now),
            Step::Ignored
        ));
    }

    #[test]
    fn parse_body_handles_plain_base64_and_bad_bodies() {
        let plain = ResponseBody {
            body: r#"{"data":{"x":1}}"#.into(),
            base64_encoded: false,
        };
        assert_eq!(parse_body(&plain), (Some(json!({"data": {"x": 1}})), None));
        let b64 = ResponseBody {
            body: base64::engine::general_purpose::STANDARD.encode(r#"{"a":true}"#),
            base64_encoded: true,
        };
        assert_eq!(parse_body(&b64), (Some(json!({"a": true})), None));
        let bad = ResponseBody {
            body: "<html>".into(),
            base64_encoded: false,
        };
        assert_eq!(parse_body(&bad), (None, Some(BodyIssue::NotJson)));
        let bad64 = ResponseBody {
            body: "!!!".into(),
            base64_encoded: true,
        };
        assert_eq!(parse_body(&bad64), (None, Some(BodyIssue::NotJson)));
        let big = ResponseBody {
            body: " ".repeat(MAX_BODY_BYTES + 1),
            base64_encoded: false,
        };
        assert_eq!(parse_body(&big), (None, Some(BodyIssue::TooLarge)));
    }
}
