//! X 自身の拒否応答（ブラウザが観測した `CreateTweet` など）を、固定の診断候補へ変換する。
use regex::{Captures, Regex};
use serde::Serialize;
use serde_json::{Value, json};
use std::collections::{BTreeMap, HashSet};
use std::sync::LazyLock;

// 生のmessage・任意のcode・request IDは、MCP応答・標準出力・診断へ返さない。分類は数字のコードと
// HTTP 状態だけから付ける。

/// 数字のコードと、それが示す固定の分類。
/// 226（自動化の疑い）ほかは X の v1.1／GraphQL の慣例に基づく。ブラウザ経由で実際に出るかは未確認。
/// 表にないコードは分類に使わず、MCP応答にも出さない。
const CODE_REASONS: &[(u32, &str)] = &[
    (226, "automation_suspected"),
    (344, "daily_limit"),
    (185, "daily_limit"),
    (187, "duplicate"),
    (186, "text_too_long"),
    (326, "account_locked"),
    (64, "account_suspended"),
    (88, "rate_limit"),
    (32, "authentication"),
    (215, "authentication"),
    (89, "session_mismatch"),
    (353, "session_mismatch"),
    (324, "media"),
];

fn code_reason(code: u32) -> Option<&'static str> {
    CODE_REASONS
        .iter()
        .find_map(|(c, reason)| (*c == code).then_some(*reason))
}

/// 整数、または6桁以下の数字だけの文字列を数として読む（型が未確認のため両方を受ける）。
fn parse_number(v: &Value) -> Option<u32> {
    let number = match v {
        Value::Number(n) => n.as_u64().and_then(|c| u32::try_from(c).ok()),
        Value::String(s)
            if !s.is_empty() && s.len() <= 6 && s.bytes().all(|b| b.is_ascii_digit()) =>
        {
            s.parse().ok()
        }
        _ => None,
    };
    number.filter(|c| *c <= 999_999)
}

/// 本文の数字のコード（最上位の `code` と `errors[].code`。先頭 8 件まで）
fn read_codes(body: &Value) -> Vec<u32> {
    let errors = body["errors"]
        .as_array()
        .into_iter()
        .flatten()
        .take(8)
        .map(|e| &e["code"]);
    std::iter::once(&body["code"])
        .chain(errors)
        .filter_map(parse_number)
        .collect()
}

/// X 自身の応答（ブラウザが観測した `CreateTweet` など）の拒否の詳細。
///
/// `http_status` は X の応答の HTTP 状態、`body` は応答本文（読めたときだけ）。分類は `errors[].code`
/// （と最上位の `code`）の数字を `CODE_REASONS` で引いた結果と、HTTP 状態だけから付ける。X の文面
/// （`message`）は読まない。コードで分類できなければ、429 は `rate_limit`、401 は `authentication`、
/// それ以外は `unknown`。X が返した拒否なので、`xHttpStatus` と `xRejected: true` を必ず付ける
/// （冷却の判定で、X が拒否した事実を分類できない場合も落とさないため）。
pub(crate) fn x_details(http_status: u16, body: Option<&Value>) -> Value {
    let codes = body.map(read_codes).unwrap_or_default();
    let mut reasons: Vec<&str> = Vec::new();
    for reason in codes.iter().filter_map(|c| code_reason(*c)) {
        if !reasons.contains(&reason) {
            reasons.push(reason);
        }
    }
    let from_code = !reasons.is_empty();
    if !from_code {
        reasons.push(match http_status {
            429 => "rate_limit",
            401 => "authentication",
            _ => "unknown",
        });
    }
    let mut out = json!({"httpStatus":http_status,"xHttpStatus":http_status,"xRejected":true,
        "rejectionReasons":reasons,
        "rejectionReasonSource":if from_code{"x_code"}else{"x_http_status"}});
    if let Some(code) = codes.iter().find(|c| code_reason(**c).is_some()) {
        out["xErrorCode"] = json!(code);
    }
    out
}

const NEXT_STEP_UNCERTAIN: &str = "The post may have been created. Do not call post_tweet again yet. Wait several minutes, then call get_my_posts for this account and look for this text. Resend only if it is still absent and the user still wants it; immediate resends have been rejected again.";
const NEXT_STEP_THROTTLED: &str = "X appears to be limiting posts from this account. Do not resend right away. If the response has retryAfter, do not call post_tweet again until that time and tell the user. Tell the user, wait several minutes or longer, and call get_my_posts to check whether the post exists before any resend.";
const NEXT_STEP_OTHER: &str = "Call get_my_posts for this account to check whether the post exists before calling post_tweet again. Do not resend repeatedly.";

/// 投稿作成段階の失敗に付ける、AI向けの固定の次の手順。対象外のコードはNone。
pub(crate) fn post_creation_next_step(code: &str, details: &Value) -> Option<&'static str> {
    if !matches!(code, "API_REJECTED" | "API_HTTP_ERROR" | "POST_UNCERTAIN") {
        return None;
    }
    let has = |reason: &str| {
        details["rejectionReasons"]
            .as_array()
            .is_some_and(|r| r.iter().any(|v| v == reason))
    };
    Some(if code == "POST_UNCERTAIN" || has("post_id_missing") {
        NEXT_STEP_UNCERTAIN
    } else if has("automation_suspected")
        || has("rate_limit")
        || has("daily_limit")
        || has("account_locked")
        || has("account_suspended")
    {
        NEXT_STEP_THROTTLED
    } else {
        NEXT_STEP_OTHER
    })
}

// ---- 拒否文面の伏字（利用者が CLI で期限付きに有効にしたときだけ、本人限定のローカルへ記録する） ----
// 元は、ブラウザが受け取った CreateTweet・upload の応答の errors[].message（network::Observation の本文）。
// 製品から X の内部 API は呼ばない。要求ヘッダー・Cookie・本文そのものは記録に入れない。

const MAX_FIELD_BYTES: usize = 4096;
const MAX_TEXT_CHARS: usize = 500;
const MIN_KNOWN_CHARS: usize = 4;
const FRAGMENT_CHARS: usize = 10;
const SECRET: &str = "<secret>";
const POST_TEXT: &str = "<post_text>";

type Counts = BTreeMap<&'static str, u32>;

/// X の拒否応答から取り出した、伏字済みの記録用の欄。
/// 生の文面は持たず、Debug は中身を出さない。
#[derive(Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub(crate) struct RejectionCapture {
    body_keys: Vec<String>,
    x_codes: Vec<u32>,
    texts: Vec<CapturedText>,
    #[serde(skip_serializing_if = "Option::is_none")]
    text_dropped: Option<&'static str>,
    redactions: Counts,
}

#[derive(Clone, Serialize)]
struct CapturedText {
    field: String,
    text: Option<String>,
    truncated: bool,
}

impl std::fmt::Debug for RejectionCapture {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("RejectionCapture(<redacted>)")
    }
}

struct Patterns {
    placeholder: Regex,
    key_name: Regex,
    url: Regex,
    email: Regex,
    phone: Regex,
    key_value: Regex,
    ipv4: Regex,
    host_port: Regex,
    user: Regex,
    token: Regex,
    number: Regex,
}

static PATTERNS: LazyLock<Patterns> = LazyLock::new(|| {
    let re = |p: &str| Regex::new(p).expect("static regex");
    Patterns {
        placeholder: re(r"<(?:secret|post_text|url|email|phone|host|user|token|n)>"),
        key_name: re(r"^[a-z][a-z0-9_]{0,31}$"),
        url: re(r#"(?i)(?:https?://|www\.)[^\s<>"']+"#),
        email: re(r"[A-Za-z0-9._%+\-]+@[A-Za-z0-9\-]+(?:\.[A-Za-z0-9\-]+)+"),
        // 国番号付き・区切り付きの電話番号。区切りなしの長い数字は number が伏せる。
        phone: re(
            r"\+?[0-9]{1,3}[\s\-.]?\(?[0-9]{2,4}\)?[\s\-.][0-9]{3,4}(?:[\s\-.]?[0-9]{3,4})?\b",
        ),
        key_value: re(
            r#"(?i)\b([\w-]*(?:cookie|token|ct0|bearer|authorization|password|secret|api_key|session|csrf)[\w-]*)["']?\s*[=:]\s*(?:bearer\s+)?["']?[^\s"',;<]+"#,
        ),
        ipv4: re(r"\b[0-9]{1,3}(?:\.[0-9]{1,3}){3}(?::[0-9]{1,5})?\b"),
        host_port: re(r"(?i)\b(?:localhost|(?:[a-z0-9\-]+\.)+[a-z0-9\-]+):[0-9]{2,5}\b"),
        user: re(r"\B@\w+"),
        token: re(r"[A-Za-z0-9_+/~.\-]{8,}"),
        number: re(r"[0-9]{5,}"),
    }
});

/// 既知の値と本文を、大文字小文字を無視した完全一致で探すための準備済みの針。
struct Needles {
    /// (針, 置換先, 件数の種類)。本文が先頭、残りは長い順。
    replace: Vec<(Vec<char>, &'static str, &'static str)>,
    /// 本文の10文字の窓。
    windows: HashSet<Vec<char>>,
}

impl Needles {
    fn new<'a>(values: impl Iterator<Item = &'a str>, post_text: Option<&str>) -> Self {
        let mut replace = Vec::new();
        let mut windows = HashSet::new();
        if let Some(post) = post_text {
            let folded = fold(&normalize(post));
            if folded.len() >= FRAGMENT_CHARS {
                windows.extend(folded.windows(FRAGMENT_CHARS).map(<[char]>::to_vec));
            }
            if folded.len() >= MIN_KNOWN_CHARS {
                replace.push((folded, POST_TEXT, "post_text"));
            }
        }
        let mut known: Vec<Vec<char>> = values
            .map(|v| fold(&normalize(v)))
            .filter(|v| v.len() >= MIN_KNOWN_CHARS)
            .collect();
        known.sort_by(|a, b| b.len().cmp(&a.len()).then_with(|| a.cmp(b)));
        known.dedup();
        replace.extend(known.into_iter().map(|v| (v, SECRET, "known_value")));
        Self { replace, windows }
    }

    /// 伏字後に既知の値・本文の断片が残っているか（最後の検査）。
    fn leaks(&self, text: &str) -> bool {
        let stripped = PATTERNS.placeholder.replace_all(text, "\u{1}");
        let folded = fold(&stripped);
        self.replace
            .iter()
            .any(|(n, _, _)| folded.windows(n.len()).any(|w| w == n.as_slice()))
            || (!self.windows.is_empty()
                && folded
                    .windows(FRAGMENT_CHARS)
                    .any(|w| self.windows.contains(w)))
    }
}

fn bump(counts: &mut Counts, kind: &'static str, n: u32) {
    if n > 0 {
        *counts.entry(kind).or_default() += n;
    }
}

/// 全角の ASCII（U+FF01〜U+FF5E）を半角へ、ハイフン類（U+2010〜U+2015・U+2212）を `-` へ直す
/// （NFKC 相当のうちパターンの取りこぼしに効く部分。依存を足さず文字数も変えない）。
fn fold_width(c: char) -> char {
    match c {
        '\u{FF01}'..='\u{FF5E}' => char::from_u32(c as u32 - 0xFEE0).unwrap_or(c),
        '\u{2010}'..='\u{2015}' | '\u{2212}' => '-',
        _ => c,
    }
}

/// 規則1: 制御文字と空白を1つの空白にまとめ、前後を削る。全角の英数字・記号は半角へ、ハイフン類は `-` へ直す。
fn normalize(s: &str) -> String {
    let mut out = String::with_capacity(s.len());
    let mut space = false;
    for c in s.chars() {
        if c.is_control() || c.is_whitespace() {
            space = true;
        } else {
            if space && !out.is_empty() {
                out.push(' ');
            }
            space = false;
            out.push(fold_width(c));
        }
    }
    out
}

/// 文字数を変えない小文字化（位置の対応を保つ）。
fn fold(s: &str) -> Vec<char> {
    s.chars()
        .map(|c| c.to_lowercase().next().unwrap_or(c))
        .collect()
}

/// 付与済みの置換記号は触らず、その間の部分だけに `f` を適用する。
fn map_segments(text: &str, mut f: impl FnMut(&str) -> String) -> String {
    let mut out = String::with_capacity(text.len());
    let mut last = 0;
    for m in PATTERNS.placeholder.find_iter(text) {
        out.push_str(&f(&text[last..m.start()]));
        out.push_str(m.as_str());
        last = m.end();
    }
    out.push_str(&f(&text[last..]));
    out
}

/// 規則2: 既知の値（本文を含む）の完全一致を伏せる。
fn scrub_known(text: &str, needles: &Needles, counts: &mut Counts) -> String {
    map_segments(text, |seg| {
        let chars: Vec<char> = seg.chars().collect();
        let folded = fold(seg);
        let mut out = String::with_capacity(seg.len());
        let mut i = 0;
        'scan: while i < chars.len() {
            for (needle, repl, kind) in &needles.replace {
                if folded[i..].starts_with(needle) {
                    out.push_str(repl);
                    bump(counts, kind, 1);
                    i += needle.len();
                    continue 'scan;
                }
            }
            out.push(chars[i]);
            i += 1;
        }
        out
    })
}

/// 規則3: 本文と共通する10文字以上の部分を伏せる。
fn scrub_fragments(text: &str, needles: &Needles, counts: &mut Counts) -> String {
    if needles.windows.is_empty() {
        return text.to_owned();
    }
    map_segments(text, |seg| {
        let chars: Vec<char> = seg.chars().collect();
        let folded = fold(seg);
        let mut covered = vec![false; chars.len()];
        for (i, w) in folded.windows(FRAGMENT_CHARS).enumerate() {
            if needles.windows.contains(w) {
                covered[i..i + FRAGMENT_CHARS].fill(true);
            }
        }
        let mut out = String::with_capacity(seg.len());
        let mut in_run = false;
        for (c, hit) in chars.into_iter().zip(covered) {
            if hit {
                if !in_run {
                    out.push_str(POST_TEXT);
                    bump(counts, "post_text", 1);
                }
            } else {
                out.push(c);
            }
            in_run = hit;
        }
        out
    })
}

fn replace_counted(
    re: &Regex,
    text: &str,
    template: &str,
    kind: &'static str,
    counts: &mut Counts,
) -> String {
    let mut n = 0u32;
    let out = re
        .replace_all(text, |caps: &Captures| {
            n += 1;
            let mut s = String::new();
            caps.expand(template, &mut s);
            s
        })
        .into_owned();
    bump(counts, kind, n);
    out
}

/// 規則4: パターンによる伏字（URL・メール・電話・鍵と値・ホスト・@ユーザー・トークン状・長い数字）。
fn scrub_patterns(text: &str, counts: &mut Counts) -> String {
    let p = &*PATTERNS;
    let mut t = replace_counted(&p.url, text, "<url>", "url", counts);
    t = replace_counted(&p.email, &t, "<email>", "email", counts);
    t = replace_counted(&p.key_value, &t, "${1}=<secret>", "key_value", counts);
    t = replace_counted(&p.ipv4, &t, "<host>", "host", counts);
    t = replace_counted(&p.host_port, &t, "<host>", "host", counts);
    // 電話は IPv4・host:port の後（`192.168.10.200` の前半を電話と誤認しないため）。
    t = replace_counted(&p.phone, &t, "<phone>", "phone", counts);
    t = replace_counted(&p.user, &t, "<user>", "user", counts);
    let mut n = 0u32;
    t = p
        .token
        .replace_all(&t, |caps: &Captures| {
            let m = &caps[0];
            let alpha = m.chars().any(|c| c.is_ascii_alphabetic());
            let digit = m.chars().any(|c| c.is_ascii_digit());
            if m.len() >= 32 || (alpha && digit) {
                n += 1;
                "<token>".to_owned()
            } else {
                m.to_owned()
            }
        })
        .into_owned();
    bump(counts, "token", n);
    replace_counted(&p.number, &t, "<n>", "number", counts)
}

/// 規則5: 500文字で切る。
fn clip(text: String, truncated: &mut bool) -> String {
    if text.chars().nth(MAX_TEXT_CHARS).is_some() {
        *truncated = true;
        text.chars().take(MAX_TEXT_CHARS).collect()
    } else {
        text
    }
}

/// 規則6: 検査に通らなければ text を捨てる。捨てたら true。
fn verify(entry: &mut CapturedText, needles: &Needles) -> bool {
    if entry.text.as_deref().is_some_and(|t| needles.leaks(t)) {
        entry.text = None;
        return true;
    }
    false
}

fn read_fields(body: &Value) -> Vec<(String, &str)> {
    fn push<'a>(out: &mut Vec<(String, &'a str)>, name: String, v: &'a Value) {
        if let Some(s) = v.as_str().filter(|s| s.len() <= MAX_FIELD_BYTES) {
            out.push((name, s));
        }
    }
    let mut out = Vec::new();
    push(&mut out, "message".into(), &body["message"]);
    push(&mut out, "msg".into(), &body["msg"]);
    push(&mut out, "error".into(), &body["error"]);
    push(&mut out, "error.message".into(), &body["error"]["message"]);
    push(&mut out, "detail".into(), &body["detail"]);
    let errors = body["errors"].as_array().into_iter().flatten().take(8);
    for (i, e) in errors.enumerate() {
        push(&mut out, format!("errors[{i}].message"), &e["message"]);
    }
    out
}

/// X の応答本文から記録用の欄を取り出し、規則1〜6（正規化→既知の値→本文の断片→パターン→切り詰め→最後の検査）
/// をこの順に行う。`known` には本人のユーザー名・表示名など既知の値を、`post_text` には投稿の本文を渡す。
pub(crate) fn capture(body: &Value, known: &[&str], post_text: Option<&str>) -> RejectionCapture {
    let needles = Needles::new(known.iter().copied(), post_text);
    let mut redactions = Counts::new();
    let mut texts = Vec::new();
    let mut dropped = false;
    for (field, raw) in read_fields(body) {
        let mut text = normalize(raw);
        if text.is_empty() {
            continue;
        }
        text = scrub_known(&text, &needles, &mut redactions);
        text = scrub_fragments(&text, &needles, &mut redactions);
        text = scrub_patterns(&text, &mut redactions);
        let mut truncated = false;
        let mut entry = CapturedText {
            field,
            text: Some(clip(text, &mut truncated)),
            truncated,
        };
        dropped |= verify(&mut entry, &needles);
        texts.push(entry);
    }
    let body_keys = body
        .as_object()
        .into_iter()
        .flat_map(|o| o.keys())
        .filter(|k| PATTERNS.key_name.is_match(k))
        .take(16)
        .cloned()
        .collect();
    RejectionCapture {
        body_keys,
        x_codes: read_codes(body),
        texts,
        text_dropped: dropped.then_some("verification_failed"),
        redactions,
    }
}

impl RejectionCapture {
    /// 記録する本文の欄が1つも無いか（記録する価値がない）。
    pub(crate) fn is_empty(&self) -> bool {
        self.texts.is_empty() && self.x_codes.is_empty()
    }

    pub(crate) fn to_value(&self) -> Value {
        serde_json::to_value(self).unwrap_or(Value::Null)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn counts(pairs: &[(&'static str, u32)]) -> Counts {
        pairs.iter().copied().collect()
    }

    fn needles(known: &[&str], post: Option<&str>) -> Needles {
        Needles::new(known.iter().copied(), post)
    }

    fn texts_of(body: &Value, known: &[&str], post: Option<&str>) -> Value {
        capture(body, known, post).to_value()["texts"].clone()
    }

    fn first_text(body: &Value, known: &[&str], post: Option<&str>) -> String {
        texts_of(body, known, post)[0]["text"]
            .as_str()
            .unwrap_or("<none>")
            .to_owned()
    }

    fn msg(text: &str) -> String {
        first_text(&json!({"message": text}), &[], None)
    }

    mod code_reason {
        use super::*;

        macro_rules! reason_of {
            ($($name:ident: $code:expr => $reason:expr,)*) => {$(
                #[test]
                fn $name() {
                    assert_eq!(code_reason($code), Some($reason));
                }
            )*};
        }

        reason_of! {
            c226: 226 => "automation_suspected",
            c344: 344 => "daily_limit",
            c185: 185 => "daily_limit",
            c187: 187 => "duplicate",
            c186: 186 => "text_too_long",
            c326: 326 => "account_locked",
            c64: 64 => "account_suspended",
            c88: 88 => "rate_limit",
            c32: 32 => "authentication",
            c215: 215 => "authentication",
            c89: 89 => "session_mismatch",
            c353: 353 => "session_mismatch",
            c324: 324 => "media",
        }

        #[test]
        fn a_code_outside_the_table() {
            assert_eq!(code_reason(9999), None);
        }
    }

    mod parse_number {
        use super::*;

        #[test]
        fn an_integer() {
            assert_eq!(parse_number(&json!(226)), Some(226));
        }

        #[test]
        fn a_digit_string() {
            assert_eq!(parse_number(&json!("344")), Some(344));
        }

        #[test]
        fn the_largest_six_digit_string() {
            assert_eq!(parse_number(&json!("999999")), Some(999_999));
        }

        #[test]
        fn an_integer_just_above_the_limit() {
            assert_eq!(parse_number(&json!(1_000_000)), None);
        }

        #[test]
        fn an_integer_that_does_not_fit_in_u32() {
            assert_eq!(parse_number(&json!(u64::MAX)), None);
        }

        #[test]
        fn a_seven_digit_string() {
            assert_eq!(parse_number(&json!("1234567")), None);
        }

        #[test]
        fn an_empty_string() {
            assert_eq!(parse_number(&json!("")), None);
        }

        #[test]
        fn a_string_with_a_sign() {
            assert_eq!(parse_number(&json!("+12")), None);
        }

        #[test]
        fn a_non_ascii_digit_string() {
            assert_eq!(parse_number(&json!("١٢٣")), None);
        }

        #[test]
        fn a_negative_integer() {
            assert_eq!(parse_number(&json!(-1)), None);
        }

        #[test]
        fn a_fraction() {
            assert_eq!(parse_number(&json!(1.5)), None);
        }

        #[test]
        fn a_word() {
            assert_eq!(parse_number(&json!("ProxyError")), None);
        }

        #[test]
        fn null_and_booleans() {
            assert_eq!(parse_number(&json!(null)), None);
        }
    }

    mod read_codes {
        use super::*;

        #[test]
        fn the_top_level_code_comes_before_the_error_codes() {
            let body = json!({"code": 429, "errors": [{"code": 226}]});
            assert_eq!(read_codes(&body), vec![429, 226]);
        }

        #[test]
        fn entries_that_are_not_numbers_are_skipped() {
            let body = json!({"errors": [{"code": "x"}, {"message": "m"}, {"code": "88"}]});
            assert_eq!(read_codes(&body), vec![88]);
        }

        #[test]
        fn only_the_first_eight_errors_are_read() {
            let errors: Vec<_> = (1..=10).map(|n| json!({"code": n})).collect();
            let body = json!({"errors": errors});
            assert_eq!(read_codes(&body), (1..=8).collect::<Vec<_>>());
        }

        #[test]
        fn a_body_without_codes() {
            assert_eq!(read_codes(&json!({})), Vec::<u32>::new());
        }

        #[test]
        fn errors_that_is_not_an_array() {
            assert_eq!(
                read_codes(&json!({"errors": {"code": 1}})),
                Vec::<u32>::new()
            );
        }
    }

    mod x_details {
        use super::*;

        fn with_body(status: u16, body: Value) -> Value {
            x_details(status, Some(&body))
        }

        #[test]
        fn a_known_code_gives_the_whole_detail() {
            let v = with_body(
                200,
                json!({"errors":[{"code":344,"message":"Rate limit text"},{"code":9999}]}),
            );
            assert_eq!(
                v,
                json!({"httpStatus":200,"xHttpStatus":200,"xRejected":true,
                    "rejectionReasons":["daily_limit"],
                    "rejectionReasonSource":"x_code","xErrorCode":344})
            );
        }

        #[test]
        fn a_code_in_a_string_is_read() {
            let v = with_body(200, json!({"code": "344"}));
            assert_eq!(v["xErrorCode"], 344);
        }

        #[test]
        fn the_top_level_code_is_read() {
            let v = with_body(200, json!({"code": 187}));
            assert_eq!(v["rejectionReasons"], json!(["duplicate"]));
        }

        #[test]
        fn reasons_are_a_union_without_repeats_in_first_seen_order() {
            let v = with_body(
                200,
                json!({"errors":[{"code":226},{"code":"88"},{"code":226}]}),
            );
            assert_eq!(
                v["rejectionReasons"],
                json!(["automation_suspected", "rate_limit"])
            );
        }

        #[test]
        fn two_codes_with_the_same_reason_give_it_once() {
            let v = with_body(200, json!({"errors":[{"code":344},{"code":185}]}));
            assert_eq!(v["rejectionReasons"], json!(["daily_limit"]));
        }

        #[test]
        fn the_reported_code_is_the_first_known_one() {
            let v = with_body(
                200,
                json!({"errors":[{"code":9999},{"code":88},{"code":226}]}),
            );
            assert_eq!(v["xErrorCode"], 88);
        }

        #[test]
        fn a_code_beats_the_http_status() {
            let v = with_body(429, json!({"code": 187}));
            assert_eq!(v["rejectionReasons"], json!(["duplicate"]));
        }

        #[test]
        fn an_unknown_code_is_not_classified() {
            let v = with_body(200, json!({"errors":[{"code":9999}]}));
            assert_eq!(v["rejectionReasons"], json!(["unknown"]));
        }

        #[test]
        fn an_unknown_code_is_not_reported() {
            let v = with_body(200, json!({"code": 999001}));
            assert_eq!(v.get("xErrorCode"), None);
        }

        #[test]
        fn an_unknown_code_is_not_echoed_anywhere() {
            let v = with_body(200, json!({"code": 999001}));
            assert!(!v.to_string().contains("999001"));
        }

        #[test]
        fn an_unknown_code_falls_back_to_the_http_status_source() {
            let v = with_body(429, json!({"code": 999001}));
            assert_eq!(
                (
                    v["rejectionReasons"].clone(),
                    v["rejectionReasonSource"].clone()
                ),
                (json!(["rate_limit"]), json!("x_http_status"))
            );
        }

        #[test]
        fn status_429_without_a_body_is_rate_limit() {
            assert_eq!(
                x_details(429, None)["rejectionReasons"],
                json!(["rate_limit"])
            );
        }

        #[test]
        fn status_401_without_a_body_is_authentication() {
            assert_eq!(
                x_details(401, None)["rejectionReasons"],
                json!(["authentication"])
            );
        }

        #[test]
        fn another_status_without_a_body_is_unknown() {
            assert_eq!(x_details(403, None)["rejectionReasons"], json!(["unknown"]));
        }

        #[test]
        fn a_body_without_codes_uses_the_http_status() {
            let v = with_body(
                401,
                json!({"errors":[{"message":"Could not authenticate"}]}),
            );
            assert_eq!(v["rejectionReasons"], json!(["authentication"]));
        }

        #[test]
        fn the_status_source_is_named() {
            assert_eq!(
                x_details(429, None)["rejectionReasonSource"],
                "x_http_status"
            );
        }

        #[test]
        fn a_status_only_detail_has_no_code() {
            assert_eq!(x_details(429, None).get("xErrorCode"), None);
        }

        #[test]
        fn the_status_is_reported_twice() {
            let v = x_details(503, None);
            assert_eq!(
                (v["httpStatus"].clone(), v["xHttpStatus"].clone()),
                (json!(503), json!(503))
            );
        }

        #[test]
        fn the_response_is_always_marked_as_rejected_by_x() {
            assert_eq!(x_details(200, None)["xRejected"], true);
        }
    }

    mod post_creation_next_step {
        use super::*;

        fn step(code: &str, reasons: &[&str]) -> Option<&'static str> {
            post_creation_next_step(code, &json!({"rejectionReasons": reasons}))
        }

        #[test]
        fn an_uncertain_post_beats_a_throttle_reason() {
            assert_eq!(
                step("POST_UNCERTAIN", &["rate_limit"]),
                Some(NEXT_STEP_UNCERTAIN)
            );
        }

        #[test]
        fn a_missing_post_id_beats_a_throttle_reason() {
            assert_eq!(
                step("API_REJECTED", &["automation_suspected", "post_id_missing"]),
                Some(NEXT_STEP_UNCERTAIN)
            );
        }

        macro_rules! throttled {
            ($($name:ident: $reason:expr,)*) => {$(
                #[test]
                fn $name() {
                    assert_eq!(step("API_HTTP_ERROR", &[$reason]), Some(NEXT_STEP_THROTTLED));
                }
            )*};
        }

        throttled! {
            automation_suspected: "automation_suspected",
            rate_limit: "rate_limit",
            daily_limit: "daily_limit",
            account_locked: "account_locked",
            account_suspended: "account_suspended",
        }

        #[test]
        fn the_throttle_step_mentions_retry_after() {
            assert!(NEXT_STEP_THROTTLED.contains("retryAfter"));
        }

        #[test]
        fn another_reason_gets_the_general_step() {
            assert_eq!(step("API_REJECTED", &["media"]), Some(NEXT_STEP_OTHER));
        }

        #[test]
        fn no_reasons_get_the_general_step() {
            assert_eq!(
                post_creation_next_step("API_REJECTED", &json!({})),
                Some(NEXT_STEP_OTHER)
            );
        }

        #[test]
        fn a_code_outside_the_post_creation_stage_gets_none() {
            assert_eq!(step("INVALID_TEXT", &["rate_limit"]), None);
        }
    }

    mod normalize {
        use super::*;

        #[test]
        fn an_empty_text() {
            assert_eq!(normalize(""), "");
        }

        #[test]
        fn only_whitespace() {
            assert_eq!(normalize(" \n\t "), "");
        }

        #[test]
        fn controls_and_whitespace_collapse_into_one_space() {
            assert_eq!(normalize("  a\u{0}b \n\t c\u{7f}d  "), "a b c d");
        }

        #[test]
        fn full_width_ascii_becomes_half_width() {
            assert_eq!(normalize("ＡＢＣ１２３！"), "ABC123!");
        }

        #[test]
        fn dash_variants_become_a_hyphen() {
            assert_eq!(normalize("a\u{2010}b\u{2015}c\u{2212}d"), "a-b-c-d");
        }

        #[test]
        fn other_non_ascii_text_is_kept() {
            assert_eq!(normalize("日本語 Ünï"), "日本語 Ünï");
        }
    }

    mod fold {
        use super::*;

        #[test]
        fn lowercases_without_changing_the_length() {
            assert_eq!(fold("ÀBç"), vec!['à', 'b', 'ç']);
        }

        #[test]
        fn a_character_that_lowercases_to_several_keeps_the_first() {
            assert_eq!(fold("İ").len(), 1);
        }
    }

    mod needles_new {
        use super::*;

        fn replacements(n: &Needles) -> Vec<(String, &'static str, &'static str)> {
            n.replace
                .iter()
                .map(|(chars, to, kind)| (chars.iter().collect(), *to, *kind))
                .collect()
        }

        #[test]
        fn the_post_text_comes_first_then_known_values_longest_first() {
            let n = needles(&["abcd", "abcdef"], Some("post text"));
            assert_eq!(
                replacements(&n),
                vec![
                    ("post text".to_owned(), POST_TEXT, "post_text"),
                    ("abcdef".to_owned(), SECRET, "known_value"),
                    ("abcd".to_owned(), SECRET, "known_value"),
                ]
            );
        }

        #[test]
        fn values_are_normalized_and_lowered() {
            let n = needles(&["  ＡＢＣＤ\n"], None);
            assert_eq!(
                replacements(&n),
                vec![("abcd".to_owned(), SECRET, "known_value")]
            );
        }

        #[test]
        fn a_known_value_below_four_chars_is_dropped() {
            assert_eq!(replacements(&needles(&["abc"], None)), vec![]);
        }

        #[test]
        fn a_known_value_of_exactly_four_chars_is_kept() {
            assert_eq!(replacements(&needles(&["abcd"], None)).len(), 1);
        }

        #[test]
        fn repeated_values_are_kept_once_even_in_another_case() {
            assert_eq!(replacements(&needles(&["ABCD", "abcd"], None)).len(), 1);
        }

        #[test]
        fn a_post_below_four_chars_is_dropped() {
            assert_eq!(replacements(&needles(&[], Some("abc"))), vec![]);
        }

        #[test]
        fn a_post_below_ten_chars_has_no_fragment_windows() {
            assert_eq!(needles(&[], Some("123456789")).windows.len(), 0);
        }

        #[test]
        fn a_post_of_exactly_ten_chars_has_one_window() {
            assert_eq!(needles(&[], Some("1234567890")).windows.len(), 1);
        }

        #[test]
        fn a_post_of_eleven_chars_has_two_windows() {
            assert_eq!(needles(&[], Some("12345678901")).windows.len(), 2);
        }

        #[test]
        fn no_post_and_no_values_make_empty_needles() {
            let n = needles(&[], None);
            assert_eq!((n.replace.len(), n.windows.len()), (0, 0));
        }
    }

    mod leaks {
        use super::*;

        fn probe() -> Needles {
            needles(&["leakvalue"], Some("0123456789abcdef"))
        }

        #[test]
        fn a_known_value_in_any_case() {
            assert!(probe().leaks("x LEAKVALUE y"));
        }

        #[test]
        fn a_ten_char_fragment_of_the_post() {
            assert!(probe().leaks("x 456789abcd y"));
        }

        #[test]
        fn a_nine_char_fragment_of_the_post() {
            assert!(!probe().leaks("x 456789abc y"));
        }

        #[test]
        fn placeholders_do_not_count() {
            assert!(!probe().leaks("x <secret> <post_text> y"));
        }

        #[test]
        fn a_fragment_cannot_be_formed_across_a_placeholder() {
            assert!(!probe().leaks("45678<n>9abcdef"));
        }

        #[test]
        fn empty_needles_never_leak() {
            assert!(!needles(&[], None).leaks("anything"));
        }
    }

    mod scrub_known {
        use super::*;

        fn scrub(text: &str, n: &Needles) -> (String, Counts) {
            let mut c = Counts::new();
            (scrub_known(text, n, &mut c), c)
        }

        #[test]
        fn without_needles_the_text_is_unchanged() {
            assert_eq!(scrub("a b", &needles(&[], None)).0, "a b");
        }

        #[test]
        fn a_value_matches_in_any_case() {
            assert_eq!(
                scrub("ALICE here", &needles(&["alice"], None)).0,
                "<secret> here"
            );
        }

        #[test]
        fn the_longer_value_wins_over_its_prefix() {
            let n = needles(&["alice", "alice-bob"], None);
            assert_eq!(scrub("ALICE-bob and alice", &n).0, "<secret> and <secret>");
        }

        #[test]
        fn a_value_counts_once_per_occurrence() {
            let n = needles(&["alice"], None);
            assert_eq!(scrub("alice alice", &n).1, counts(&[("known_value", 2)]));
        }

        #[test]
        fn the_post_text_is_counted_as_post_text() {
            let n = needles(&[], Some("hello world"));
            assert_eq!(scrub("say hello world!", &n).1, counts(&[("post_text", 1)]));
        }

        #[test]
        fn placeholders_already_in_the_text_are_untouched() {
            let n = needles(&["secret", "post_text"], None);
            assert_eq!(
                scrub("<secret> <post_text> ok", &n).0,
                "<secret> <post_text> ok"
            );
        }

        #[test]
        fn text_outside_placeholders_is_still_scrubbed() {
            let n = needles(&["alice"], None);
            assert_eq!(
                scrub("alice <secret> alice", &n).0,
                "<secret> <secret> <secret>"
            );
        }

        #[test]
        fn a_non_matching_text_is_not_counted() {
            assert_eq!(
                scrub("nothing", &needles(&["alice"], None)).1,
                Counts::new()
            );
        }

        #[test]
        fn a_value_with_non_ascii_text() {
            let n = needles(&["ひみつの値"], None);
            assert_eq!(
                scrub("これは ひみつの値 です", &n).0,
                "これは <secret> です"
            );
        }
    }

    mod scrub_fragments {
        use super::*;

        const POST: &str = "The quick brown fox jumps over the lazy dog";

        fn scrub(text: &str, n: &Needles) -> (String, Counts) {
            let mut c = Counts::new();
            (scrub_fragments(text, n, &mut c), c)
        }

        #[test]
        fn without_a_post_the_text_is_unchanged() {
            assert_eq!(
                scrub("quick brown fox", &needles(&[], None)).0,
                "quick brown fox"
            );
        }

        #[test]
        fn a_shared_run_is_replaced_with_its_surrounding_spaces() {
            let n = needles(&[], Some(POST));
            assert_eq!(
                scrub("bad: quick brown fox here", &n).0,
                "bad:<post_text>here"
            );
        }

        #[test]
        fn a_run_longer_than_the_window_counts_once() {
            let n = needles(&[], Some(POST));
            assert_eq!(
                scrub("a quick brown fox jumps b", &n).1,
                counts(&[("post_text", 1)])
            );
        }

        #[test]
        fn two_separate_runs_count_twice() {
            let n = needles(&[], Some(POST));
            let text = "quick brown fox ### the lazy dog";
            assert_eq!(scrub(text, &n).1, counts(&[("post_text", 2)]));
        }

        #[test]
        fn nine_shared_chars_are_kept() {
            let n = needles(&[], Some(POST));
            assert_eq!(scrub("bad:quick bro, here", &n).0, "bad:quick bro, here");
        }

        #[test]
        fn exactly_ten_shared_chars_are_replaced() {
            let n = needles(&[], Some(POST));
            assert_eq!(scrub("[quick brow]", &n).0, "[<post_text>]");
        }

        #[test]
        fn a_run_is_found_in_any_case() {
            let n = needles(&[], Some(POST));
            assert_eq!(scrub("[QUICK BROWN]", &n).0, "[<post_text>]");
        }

        #[test]
        fn placeholders_are_not_part_of_a_run() {
            let n = needles(&[], Some(POST));
            assert_eq!(scrub("quick <n> brown", &n).0, "quick <n> brown");
        }
    }

    mod scrub_patterns {
        use super::*;

        fn scrub(text: &str) -> String {
            msg(text)
        }

        #[test]
        fn urls_with_either_scheme_or_www() {
            assert_eq!(
                scrub("go https://ex.com/a?b=1 or WWW.ex.com/x now"),
                "go <url> or <url> now"
            );
        }

        #[test]
        fn an_email_address() {
            assert_eq!(scrub("mail me.x@ex.co.jp now"), "mail <email> now");
        }

        #[test]
        fn a_full_width_email_address() {
            assert_eq!(
                scrub("mail ａｂｃ＠ｅｘ．ｃｏ．ｊｐ now"),
                "mail <email> now"
            );
        }

        #[test]
        fn phone_numbers_with_country_code_or_separators() {
            assert_eq!(
                scrub("call +81 90-1234-5678 or 03 1234 5678 now"),
                "call <phone> or <phone> now"
            );
        }

        #[test]
        fn full_width_and_dash_variant_phone_numbers() {
            assert_eq!(
                scrub("call ０９０－１２３４－５６７８ or 090\u{2212}1234\u{2010}5678"),
                "call <phone> or <phone>"
            );
        }

        #[test]
        fn key_value_pairs_of_secret_names() {
            assert_eq!(
                scrub("Cookie: abc; auth_token=zzz9 ct0 = q"),
                "Cookie=<secret>; auth_token=<secret> ct0=<secret>"
            );
        }

        #[test]
        fn a_bearer_authorization_value() {
            assert_eq!(
                scrub("Authorization: Bearer abcdef rest"),
                "Authorization=<secret> rest"
            );
        }

        #[test]
        fn ipv4_with_and_without_a_port_and_host_port() {
            assert_eq!(
                scrub("at 10.0.0.1:8080 and 10.0.0.2 and proxy.ex.net:3128"),
                "at <host> and <host> and <host>"
            );
        }

        #[test]
        fn the_front_of_an_ipv4_is_not_a_phone_number() {
            assert_eq!(
                scrub("from 192.168.10.200 and 172.16.254.1:8080"),
                "from <host> and <host>"
            );
        }

        #[test]
        fn an_at_user() {
            assert_eq!(scrub("by @some_user, ok"), "by <user>, ok");
        }

        #[test]
        fn a_token_that_mixes_letters_and_digits() {
            assert_eq!(scrub("tok Abc12345Z end"), "tok <token> end");
        }

        #[test]
        fn a_token_of_32_chars_without_digits() {
            assert_eq!(
                scrub(&format!("long {} end", "a".repeat(32))),
                "long <token> end"
            );
        }

        #[test]
        fn a_token_of_31_letters_is_kept() {
            let text = format!("long {} end", "a".repeat(31));
            assert_eq!(scrub(&text), text);
        }

        #[test]
        fn digits_of_five_or_more_become_a_number_mark() {
            assert_eq!(scrub("id 12345 and 123456"), "id <n> and <n>");
        }

        #[test]
        fn digits_of_four_are_kept() {
            assert_eq!(scrub("code 1234 end"), "code 1234 end");
        }

        #[test]
        fn eight_digits_become_a_number_mark_not_a_token() {
            assert_eq!(scrub("x 12345678 y"), "x <n> y");
        }

        #[test]
        fn short_words_and_non_english_text_are_kept() {
            let text = "Error 4040 ProxyError-private-code 日本語のエラー Ünïcode word";
            assert_eq!(scrub(text), text);
        }

        #[test]
        fn each_kind_is_counted() {
            let mut c = Counts::new();
            scrub_patterns("https://a.example/x me@ex.com 10.0.0.1 @u 12345", &mut c);
            assert_eq!(
                c,
                counts(&[
                    ("url", 1),
                    ("email", 1),
                    ("host", 1),
                    ("user", 1),
                    ("number", 1)
                ])
            );
        }
    }

    mod clip {
        use super::*;

        #[test]
        fn exactly_500_chars_are_kept() {
            let mut truncated = false;
            let text = clip("あ".repeat(500), &mut truncated);
            assert_eq!((text.chars().count(), truncated), (500, false));
        }

        #[test]
        fn one_char_over_is_cut_to_500() {
            let mut truncated = false;
            let text = clip("あ".repeat(501), &mut truncated);
            assert_eq!((text.chars().count(), truncated), (500, true));
        }
    }

    mod verify {
        use super::*;

        fn entry(text: Option<&str>) -> CapturedText {
            CapturedText {
                field: "message".into(),
                text: text.map(str::to_owned),
                truncated: false,
            }
        }

        #[test]
        fn a_text_that_still_holds_a_value_is_dropped() {
            let mut e = entry(Some("a LEAKVALUE b"));
            assert_eq!(
                (verify(&mut e, &needles(&["leakvalue"], None)), e.text),
                (true, None)
            );
        }

        #[test]
        fn a_clean_text_is_kept() {
            let mut e = entry(Some("clean"));
            assert_eq!(
                (verify(&mut e, &needles(&["leakvalue"], None)), e.text),
                (false, Some("clean".to_owned()))
            );
        }

        #[test]
        fn an_entry_without_text_is_not_a_failure() {
            let mut e = entry(None);
            assert!(!verify(&mut e, &needles(&["leakvalue"], None)));
        }
    }

    mod read_fields {
        use super::*;

        fn names(body: &Value) -> Vec<String> {
            read_fields(body)
                .into_iter()
                .map(|(name, _)| name)
                .collect()
        }

        #[test]
        fn the_allowed_fields_in_order() {
            let body = json!({
                "detail": "d", "error": {"message": "em"}, "msg": "m2", "message": "m1",
                "errors": [{"message": "x1"}, {"message": "x2"}]
            });
            assert_eq!(
                names(&body),
                [
                    "message",
                    "msg",
                    "error.message",
                    "detail",
                    "errors[0].message",
                    "errors[1].message"
                ]
            );
        }

        #[test]
        fn a_string_error_is_the_error_field() {
            assert_eq!(names(&json!({"error": "e1"})), ["error"]);
        }

        #[test]
        fn fields_outside_the_list_are_ignored() {
            assert_eq!(
                names(&json!({"data": {"message": "hidden"}})),
                Vec::<String>::new()
            );
        }

        #[test]
        fn a_field_that_is_not_a_string_is_ignored() {
            assert_eq!(
                names(&json!({"message": 1, "msg": null})),
                Vec::<String>::new()
            );
        }

        #[test]
        fn a_field_of_4096_bytes_is_kept() {
            assert_eq!(names(&json!({"message": "x".repeat(4096)})), ["message"]);
        }

        #[test]
        fn a_field_of_4097_bytes_is_ignored() {
            assert_eq!(
                names(&json!({"message": "x".repeat(4097)})),
                Vec::<String>::new()
            );
        }

        #[test]
        fn only_the_first_eight_errors_are_read() {
            let errors: Vec<_> = (0..10).map(|_| json!({"message": "m"})).collect();
            assert_eq!(names(&json!({"errors": errors})).len(), 8);
        }
    }

    mod capture {
        use super::*;

        fn value(body: &Value) -> Value {
            capture(body, &[], None).to_value()
        }

        #[test]
        fn x_codes_are_read_from_the_top_and_the_errors() {
            let body = json!({"code": 429, "errors": [{"code": 226}, {"code": "ProxyError-private-code"}]});
            assert_eq!(value(&body)["xCodes"], json!([429, 226]));
        }

        #[test]
        fn body_keys_keep_only_lowercase_snake_names_in_order() {
            let body = json!({"code": 1, "Bad-Key": 1, "data": {}, "a1_b": 1});
            assert_eq!(value(&body)["bodyKeys"], json!(["code", "data", "a1_b"]));
        }

        #[test]
        fn a_body_key_of_32_chars_is_kept() {
            let key = format!("a{}", "b".repeat(31));
            assert_eq!(
                value(&json!({ (key.clone()): 1 }))["bodyKeys"],
                json!([key])
            );
        }

        #[test]
        fn a_body_key_of_33_chars_is_dropped() {
            let key = format!("a{}", "b".repeat(32));
            assert_eq!(value(&json!({ (key): 1 }))["bodyKeys"], json!([]));
        }

        #[test]
        fn at_most_16_body_keys() {
            let many: serde_json::Map<String, Value> =
                (0..20).map(|i| (format!("k{i}"), json!(1))).collect();
            assert_eq!(
                value(&Value::Object(many))["bodyKeys"]
                    .as_array()
                    .unwrap()
                    .len(),
                16
            );
        }

        #[test]
        fn a_body_that_is_not_an_object_has_no_keys() {
            assert_eq!(value(&json!(["a"]))["bodyKeys"], json!([]));
        }

        #[test]
        fn text_fields_are_named_after_their_source() {
            let body = json!({"message": "m1", "errors": [{"message": "x1"}]});
            let fields: Vec<_> = texts_of(&body, &[], None)
                .as_array()
                .unwrap()
                .iter()
                .map(|t| t["field"].as_str().unwrap().to_owned())
                .collect();
            assert_eq!(fields, ["message", "errors[0].message"]);
        }

        #[test]
        fn a_field_that_is_blank_after_normalizing_is_skipped() {
            let body = json!({"message": " \n\t", "msg": "kept"});
            assert_eq!(texts_of(&body, &[], None).as_array().unwrap().len(), 1);
        }

        #[test]
        fn nothing_is_dropped_normally() {
            assert_eq!(value(&json!({"message": "m"})).get("textDropped"), None);
        }

        #[test]
        fn a_field_over_500_chars_is_marked_truncated() {
            let v = texts_of(&json!({"message": "あ ".repeat(400)}), &[], None);
            assert_eq!(v[0]["truncated"], true);
        }

        #[test]
        fn a_short_field_is_not_marked_truncated() {
            assert_eq!(
                texts_of(&json!({"message": "short"}), &[], None)[0]["truncated"],
                false
            );
        }

        #[test]
        fn a_truncated_field_is_exactly_500_chars() {
            let v = texts_of(&json!({"message": "あ ".repeat(400)}), &[], None);
            assert_eq!(v[0]["text"].as_str().unwrap().chars().count(), 500);
        }

        #[test]
        fn the_redaction_counts_are_reported() {
            let v = capture(&json!({"message": "alice at 10.0.0.1"}), &["alice"], None).to_value();
            assert_eq!(v["redactions"], json!({"known_value": 1, "host": 1}));
        }

        #[test]
        fn values_win_over_patterns_that_partly_match_them() {
            let body = json!({"message": "bad login: P4ssword with spaces ok"});
            assert_eq!(
                first_text(&body, &["P4ssword with spaces"], None),
                "bad login: <secret> ok"
            );
        }

        #[test]
        fn a_value_across_the_500_char_cut_leaves_no_part() {
            let message = format!("{}zqvalue99x tail", "ab ".repeat(165));
            let text = first_text(&json!({"message": message}), &["zqvalue99x"], None);
            assert!(!text.to_lowercase().contains("zqval"));
        }

        #[test]
        fn a_value_equal_to_a_placeholder_name_does_not_drop_the_text() {
            let body = json!({"message": "ct0=abc"});
            assert_eq!(
                first_text(&body, &["secret", "post_text"], None),
                "ct0=<secret>"
            );
        }

        #[test]
        fn the_post_text_is_replaced_ignoring_case_and_spacing() {
            let body = json!({"message": "rejected: hello world foo!"});
            assert_eq!(
                first_text(&body, &[], Some("Hello  world\nfoo")),
                "rejected: <post_text>!"
            );
        }

        #[test]
        fn known_values_never_remain_in_any_field() {
            let known = ["hunter2pass", "abcd-user", "10.1.2.3", "zzcookie"];
            let body = json!({
                "message": "Login failed for ABCD-USER with HUNTER2PASS via 10.1.2.3 (ct0=zzcookie)",
                "errors": [{"message": "x hunter2pass y"}, {"message": "pro\u{0}xy ABCD-\nUSER"}],
                "error": {"message": "cookie zzCOOKIE"},
            });
            let out = capture(&body, &known, Some("my post body text"))
                .to_value()
                .to_string()
                .to_lowercase();
            let leaked: Vec<_> = known.iter().filter(|k| out.contains(*k)).collect();
            assert_eq!(leaked, Vec::<&&str>::new());
        }
    }

    mod rejection_capture {
        use super::*;

        #[test]
        fn a_body_with_nothing_to_record_is_empty() {
            assert!(capture(&json!({}), &[], None).is_empty());
        }

        #[test]
        fn a_code_alone_is_worth_recording() {
            assert!(!capture(&json!({"code": 1}), &[], None).is_empty());
        }

        #[test]
        fn a_text_alone_is_worth_recording() {
            assert!(!capture(&json!({"message": "m"}), &[], None).is_empty());
        }

        #[test]
        fn a_dropped_text_is_reported_with_a_null_text() {
            let v = RejectionCapture {
                text_dropped: Some("verification_failed"),
                texts: vec![CapturedText {
                    field: "message".into(),
                    text: None,
                    truncated: false,
                }],
                ..capture(&json!({}), &[], None)
            }
            .to_value();
            assert_eq!(
                (v["textDropped"].clone(), v["texts"][0]["text"].clone()),
                (json!("verification_failed"), Value::Null)
            );
        }

        #[test]
        fn debug_hides_the_contents() {
            let cap = capture(&json!({"message": "very-private-text"}), &[], None);
            assert_eq!(format!("{cap:?}"), "RejectionCapture(<redacted>)");
        }
    }
}
