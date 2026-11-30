//! X のユーザー名ごとの投稿の一時停止（冷却）。全プロセス共通の状態ファイルで管理する。
//!
//! 冷却をかけるのは、X 自身が制限を返し、次の投稿ができないと分かり切っているときだけ
//! （レート制限・自動化の疑い・1日の上限・ロック／凍結）。拒否の直後の再送はさらに悪化させる。
//! そこで、冷却中の `post_tweet` は X へ何も送らず断る。送信中の別プロセスの排他
//! （`post_in_progress`）は冷却ではなく同時送信の防止。状態は `<状態ルート>/post-guard/<hash>.json`、排他は同じフォルダーの `<hash>.lock`。
//! `hash` は `post-guard\n` + 小文字のユーザー名（設定名ではなく X のユーザー名）の SHA-256。
//!
//! 状態には固定のコードと分類だけを入れる。本文・提供元の文面・ユーザー名・資格情報は入れない。
//! 投稿の自動再試行はしない。`finish` を呼ばずに終わると `inFlight` が残り、次の `acquire` が
//! `interrupted`（成否不明）として履歴に記録して消し、冷却は付けない。保存先が使えないときは
//! 送信せず止める（fail-closed）。
//!
//! 画面・CLI へ出す文言はここでは作らない。一覧（[`list`]）と解除（[`clear`]）はデータだけを返す。
use crate::{
    error::{AppError, Result},
    storage,
};
use chrono::{DateTime, SecondsFormat, Utc};
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use std::{
    fs::{self, File, TryLockError},
    io::Write,
    path::{Path, PathBuf},
    time::Duration,
};

const DIRECTORY: &str = "post-guard";
const SCHEMA: u32 = 1;
const MAX_STATE_BYTES: u64 = 64 * 1024;
const MAX_HISTORY: usize = 32;
const MAX_STRIKES: u32 = 64;
/// 冷却の長さの上限（分）。
const MAX_COOLDOWN_MINUTES: u64 = 24 * 60;
/// strike を 0 に戻すまでの間隔（分）。
const STRIKE_RESET_MINUTES: u64 = 48 * 60;
/// 保存した時刻が今よりこれ以上未来なら、時計が戻ったとみなす。
const CLOCK_SKEW_SECS: u64 = 120;
/// 新しい版の状態を見つけたときの拒否の長さ（分）。
const NEWER_SCHEMA_MINUTES: u64 = 15;
/// 排他を取る試行の間隔と回数（合計約500ms）。
const LOCK_STEP: Duration = Duration::from_millis(20);
const LOCK_ATTEMPTS: u32 = 25;

/// 状態に保存する `cooldown.reason` の取りうる値（応答の `cooldownReason` と同じ）。
const REASONS: [&str; 10] = [
    "min_interval",
    "post_in_progress",
    "previous_uncertain",
    "interrupted",
    "guard_state_reset",
    "automation_suspected",
    "daily_limit",
    "rate_limit",
    "account_locked",
    "unclassified_rejection",
];

/// 制限系の分類と、strike を数える冷却の基本の長さ（分）。理由は応答の `cooldownReason`。
const STRIKE_RULES: [(&str, &str, u64); 5] = [
    ("rate_limit", "rate_limit", 15),
    ("automation_suspected", "automation_suspected", 180),
    ("daily_limit", "daily_limit", 360),
    ("account_locked", "account_locked", 24 * 60),
    ("account_suspended", "account_locked", 24 * 60),
];

/// 時間の規則。本番は1分=60000ms。試験用ビルドだけが上書きできる。
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) struct Rules {
    minute_ms: u64,
}

impl Rules {
    #[cfg(any(test, not(feature = "test-fixture")))]
    pub(crate) const PRODUCTION: Rules = Rules { minute_ms: 60_000 };

    /// `minutes` 分の秒数（切り上げ、最低1秒）。
    fn secs(self, minutes: u64) -> u64 {
        self.scale_secs(minutes.saturating_mul(60))
    }

    /// `seconds` 秒の秒数（試験用の縮め方を反映。切り上げ、最低1秒）。
    fn scale_secs(self, seconds: u64) -> u64 {
        seconds
            .saturating_mul(self.minute_ms)
            .div_ceil(60_000)
            .max(1)
    }
}

/// 有効な規則。None はガード無効（試験用ビルドで未設定・`off`・不正な値のとき）。
/// 本番ビルドは環境変数を読まず、常に有効。
fn active_rules() -> Option<Rules> {
    #[cfg(feature = "test-fixture")]
    {
        // 値は `off`（無効）か、1分の代わりにするミリ秒。未設定も無効（既存の E2E を壊さないため）。
        let value = std::env::var("PLUMIVOX_POST_GUARD_TEST").ok()?;
        value
            .parse::<u64>()
            .ok()
            .filter(|ms| *ms >= 1)
            .map(|minute_ms| Rules { minute_ms })
    }
    #[cfg(not(feature = "test-fixture"))]
    {
        Some(Rules::PRODUCTION)
    }
}

fn now_secs() -> u64 {
    u64::try_from(Utc::now().timestamp()).unwrap_or(0)
}

fn rfc3339(secs: u64) -> String {
    DateTime::from_timestamp(i64::try_from(secs).unwrap_or(0), 0)
        .unwrap_or_default()
        .to_rfc3339_opts(SecondsFormat::Secs, true)
}

// ---- 状態 ----

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub(crate) struct State {
    schema: u32,
    /// 設定名。X のユーザー名と一致するときは `<user>`。
    account: String,
    updated_at: u64,
    last_attempt_at: Option<u64>,
    in_flight: Option<InFlight>,
    cooldown: Option<Cooldown>,
    strikes: u32,
    last_strike_at: Option<u64>,
    history: Vec<Event>,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub(crate) struct InFlight {
    started_at: u64,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub(crate) struct Cooldown {
    reason: String,
    from: u64,
    until: u64,
}

/// 履歴の1件。固定のコードと分類だけを持つ。
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub(crate) struct Event {
    pub(crate) at: u64,
    pub(crate) stage: String,
    pub(crate) code: String,
    pub(crate) reasons: Vec<String>,
    pub(crate) x_error_code: Option<u32>,
    pub(crate) x_http_status: Option<u16>,
}

impl State {
    fn new(label: &str, now: u64) -> Self {
        Self {
            schema: SCHEMA,
            account: label.to_owned(),
            updated_at: now,
            last_attempt_at: None,
            in_flight: None,
            cooldown: None,
            strikes: 0,
            last_strike_at: None,
            history: Vec::new(),
        }
    }

    /// 読み込んだ状態が、この版の規則で解釈できる形か。
    fn is_valid(&self) -> bool {
        let short = |text: &str| text.len() <= 64;
        self.schema == SCHEMA
            && self.account.len() <= 256
            && self.strikes <= MAX_STRIKES
            && self.history.len() <= MAX_HISTORY
            && self.cooldown.as_ref().is_none_or(|cooldown| {
                REASONS.contains(&cooldown.reason.as_str()) && cooldown.from <= cooldown.until
            })
            && self.history.iter().all(|event| {
                short(&event.stage)
                    && short(&event.code)
                    && event.reasons.len() <= 8
                    && event.reasons.iter().all(|reason| short(reason))
            })
    }

    /// 今効いている冷却。X 自身が次の投稿をできないと示した理由だけを効かせる（保存済みの
    /// `min_interval` などの撤去した理由は、期限が残っていても無視する）。
    fn active_cooldown(&self, now: u64) -> Option<&Cooldown> {
        self.cooldown
            .as_ref()
            .filter(|cooldown| cooldown.until > now && is_enforced(&cooldown.reason))
    }

    fn push_event(&mut self, event: Event) {
        self.history.push(event);
        if self.history.len() > MAX_HISTORY {
            let extra = self.history.len() - MAX_HISTORY;
            self.history.drain(..extra);
        }
    }
}

fn guard_event(now: u64, code: &str) -> Event {
    Event {
        at: now,
        stage: "post_guard".to_owned(),
        code: code.to_owned(),
        reasons: Vec::new(),
        x_error_code: None,
        x_http_status: None,
    }
}

/// 冷却を付ける理由か（X 自身が次の投稿をできないと示した拒否だけ）。
fn is_enforced(reason: &str) -> bool {
    STRIKE_RULES.iter().any(|(_, name, _)| *name == reason)
}

/// 新しい冷却を既存と合わせる。新しい期限が既存の期限より前（同じを含む）なら既存を残す。
fn merge_cooldown(state: &mut State, reason: &str, secs: u64, now: u64, rules: Rules) {
    let secs = secs.min(rules.secs(MAX_COOLDOWN_MINUTES));
    let until = now.saturating_add(secs);
    if state
        .active_cooldown(now)
        .is_some_and(|cooldown| cooldown.until >= until)
    {
        return;
    }
    state.cooldown = Some(Cooldown {
        reason: reason.to_owned(),
        from: now,
        until,
    });
}

/// 保存した時刻が今より120秒以上未来なら時計が戻ったとみなし、安全側に置き直す。
/// 冷却は `from` を今に、`until` を今＋元の長さ（上限24時間）にする。
/// 最後の投稿の試行が未来なら、今に置き直す（冷却は付けない）。
fn fix_clock(state: &mut State, now: u64, rules: Rules) {
    let limit = now.saturating_add(CLOCK_SKEW_SECS);
    let cap = rules.secs(MAX_COOLDOWN_MINUTES);
    if let Some(cooldown) = &mut state.cooldown {
        if cooldown.from > limit {
            let length = cooldown.until.saturating_sub(cooldown.from).min(cap);
            cooldown.from = now;
            cooldown.until = now.saturating_add(length);
        }
        cooldown.until = cooldown.until.min(now.saturating_add(cap));
    }
    if state.updated_at > limit {
        state.updated_at = now;
    }
    if let Some(at) = &mut state.last_strike_at
        && *at > limit
    {
        *at = now;
    }
    if let Some(flight) = &mut state.in_flight
        && flight.started_at > limit
    {
        flight.started_at = now;
    }
    for event in &mut state.history {
        if event.at > limit {
            event.at = now;
        }
    }
    if state.last_attempt_at.is_some_and(|at| at > limit) {
        state.last_attempt_at = Some(now);
    }
}

/// 最後の strike から48時間たっていたら strikes を0に戻す。
fn decay_strikes(state: &mut State, now: u64, rules: Rules) {
    let expired = state
        .last_strike_at
        .is_none_or(|at| now >= at.saturating_add(rules.secs(STRIKE_RESET_MINUTES)));
    if state.strikes > 0 && expired {
        state.strikes = 0;
        state.last_strike_at = None;
    }
}

// ---- 結果の判定（純粋な規則） ----

#[derive(Clone, Debug, PartialEq)]
struct Candidate {
    reason: &'static str,
    seconds: u64,
}

/// 投稿の結果から決まる、冷却の候補と履歴の1件。`record` が偽なら記録しない（X まで届いていない・取り消し）。
#[derive(Debug)]
struct Verdict {
    success: bool,
    record: bool,
    candidates: Vec<Candidate>,
    event: Event,
}

/// 小文字と `_` だけの短い固定語だけを残す（提供元の文面が履歴に混ざらないようにする）。
fn fixed_words(value: &Value) -> Vec<String> {
    value
        .as_array()
        .into_iter()
        .flatten()
        .filter_map(Value::as_str)
        .filter(|word| {
            !word.is_empty()
                && word.len() <= 40
                && word.bytes().all(|b| b.is_ascii_lowercase() || b == b'_')
        })
        .take(8)
        .map(str::to_owned)
        .collect()
}

fn fixed_code(code: &str) -> String {
    let valid = !code.is_empty()
        && code.len() <= 40
        && code.bytes().all(|b| b.is_ascii_uppercase() || b == b'_');
    if valid { code } else { "UNKNOWN" }.to_owned()
}

/// 結果を冷却の規則に当てはめる。
fn judge(result: &Result<Value>) -> Verdict {
    let mut event = Event {
        at: 0,
        stage: "post_creation".to_owned(),
        code: "OK".to_owned(),
        reasons: Vec::new(),
        x_error_code: None,
        x_http_status: None,
    };
    let Err(error) = result else {
        return Verdict {
            success: true,
            record: true,
            candidates: Vec::new(),
            event,
        };
    };
    let details = &error.details;
    let stage = match details["stage"].as_str() {
        Some("image_upload") => "image_upload",
        _ => "post_creation",
    };
    event.stage = stage.to_owned();
    event.code = fixed_code(&error.code);
    event.reasons = fixed_words(&details["rejectionReasons"]);
    event.x_error_code = details["xErrorCode"]
        .as_u64()
        .and_then(|code| u32::try_from(code).ok());
    event.x_http_status = details["xHttpStatus"]
        .as_u64()
        .and_then(|status| u16::try_from(status).ok());
    let has = |name: &str| event.reasons.iter().any(|reason| reason == name);
    let attempted = details["postAttempted"] == true || error.code == "POST_UNCERTAIN";

    // 冷却を付けるのは、X 自身が次の投稿をできないと示した拒否だけ（成否不明・分類できない拒否・
    // 重複（187）・クリック前に止まった試みには付けない）。
    let candidates: Vec<Candidate> = STRIKE_RULES
        .iter()
        .filter(|(name, _, _)| has(name))
        .map(|(_, reason, minutes)| Candidate {
            reason,
            seconds: minutes * 60,
        })
        .collect();
    // 履歴には、クリックした後と、画像を X へ送った後の失敗を残す（冷却は candidates だけが決める）。
    let uploaded = stage == "image_upload" && details["uploadAttempts"].as_u64().unwrap_or(0) > 0;
    let record = attempted || uploaded || !candidates.is_empty();
    Verdict {
        success: false,
        record,
        candidates,
        event,
    }
}

/// 冷却の長さ（秒）と理由。各理由の基本の長さに固定する（strikes では延ばさない）。複数なら最大を採る。
fn longest(candidates: &[Candidate], rules: Rules) -> Option<(&'static str, u64)> {
    let mut best: Option<(&'static str, u64)> = None;
    for candidate in candidates {
        let seconds = candidate.seconds.min(MAX_COOLDOWN_MINUTES * 60);
        let secs = rules.scale_secs(seconds);
        if best.is_none_or(|(_, longest)| secs > longest) {
            best = Some((candidate.reason, secs));
        }
    }
    best
}

// ---- 応答 ----

/// 冷却中の理由と期限。応答の組み立てに使う。
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct Pause {
    pub(crate) reason: String,
    pub(crate) until: u64,
    pub(crate) now: u64,
}

const NEXT_STEP_IN_PROGRESS: &str = "Nothing was sent. Another post for this account is being sent right now and this is not an X rejection. Send posts one at a time: if the user still wants this post, call post_tweet once with the same content after retryAfter.";
const NEXT_STEP_STATE: &str = "Nothing was sent. The pause state for this account was written by a newer Plumivox and was left untouched. Update Plumivox, or run `plumivox --post-guard clear` in a shell to reset it, then call post_tweet again as a new call (Plumivox never resends by itself).";
const NEXT_STEP_X_LIMITED: &str = "Nothing was sent. X itself limited or rejected posts from this account, and Plumivox paused posting. Tell the user the retryAfter time. You may lift the pause by running `plumivox --post-guard clear` in a shell and then calling post_tweet again as a new call (Plumivox never resends by itself), but sending again right after an X rejection can make X's limit longer.";

impl Pause {
    fn retry_after_seconds(&self) -> u64 {
        self.until.saturating_sub(self.now).max(1)
    }

    /// 拒否された投稿のエラーへ、冷却の理由と再開の目安を足す。
    fn annotate(&self, error: &mut AppError) {
        if !error.details.is_object() {
            error.details = json!({});
        }
        error.details["cooldownReason"] = json!(self.reason);
        error.details["retryAfter"] = json!(rfc3339(self.now + self.retry_after_seconds()));
        error.details["retryAfterSeconds"] = json!(self.retry_after_seconds());
    }

    fn into_error(self) -> AppError {
        let next_step = match self.reason.as_str() {
            "post_in_progress" => NEXT_STEP_IN_PROGRESS,
            "guard_state_reset" => NEXT_STEP_STATE,
            _ => NEXT_STEP_X_LIMITED,
        };
        let mut error = AppError::new(
            "POST_COOLDOWN",
            "Posting from this account is paused by Plumivox to avoid X limits. The post was not sent.",
        )
        .with_details(json!({
            "stage": "post_guard",
            "postAttempted": false,
            "uploadAttempts": 0,
            "nextStep": next_step,
        }));
        self.annotate(&mut error);
        error
    }
}

/// 送信前に止める理由。
#[derive(Debug)]
enum Refusal {
    Pause(Pause),
    Unavailable,
}

impl Refusal {
    fn into_error(self) -> AppError {
        match self {
            Refusal::Pause(pause) => pause.into_error(),
            Refusal::Unavailable => AppError::new(
                "POST_GUARD_UNAVAILABLE",
                "Plumivox could not read or update its posting pause state, so the post was not sent.",
            )
            .with_details(json!({
                "stage": "post_guard",
                "postAttempted": false,
                "uploadAttempts": 0,
                "nextStep": "Do not retry in a loop. Tell the user that the local storage Plumivox uses for its posting pause state is unavailable, and ask them to check the storage location and its permissions.",
            })),
        }
    }
}

// ---- 保存・排他 ----

fn unavailable() -> Refusal {
    Refusal::Unavailable
}

/// 検査済みの `post-guard\`。`create` が偽でフォルダーが無ければ None。
/// `create` が真なら、無ければ作り、作成後・既存のどちらでも本人限定にする。
/// 状態ルート・フォルダーがリンク・検査失敗なら Err（書かない・消さない）。
fn directory(root: &Path, create: bool) -> Result<Option<PathBuf>> {
    storage::validate_directory(root)?;
    let dir = root.join(DIRECTORY);
    storage::validate_directory(&dir)?;
    match fs::symlink_metadata(&dir) {
        Ok(meta) if meta.is_dir() && !storage::is_link(&meta) => {}
        Ok(_) => return Err(storage::storage()),
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => {
            if !create {
                return Ok(None);
            }
            fs::create_dir_all(&dir).map_err(|_| storage::storage())?;
            storage::validate_directory(&dir)?;
        }
        Err(_) => return Err(storage::storage()),
    }
    if create {
        storage::private_directory(&storage::normalized_canonical(&dir)?)?;
    }
    Ok(Some(dir))
}

/// ユーザー名（小文字化）から決まる保存名。
fn key_hash(user_name: &str) -> String {
    storage::hash(&format!("post-guard\n{}", user_name.to_lowercase()))
}

enum Lock {
    Held(File),
    /// 約500ms待っても取れなかった（別の投稿が送信中）。
    Busy,
}

/// 排他ロック（`<hash>.lock`）。リンクは開かない。約500msまで待って取れなければ Busy。
fn lock(dir: &Path, hash: &str) -> Result<Lock> {
    let mut options = storage::read_options();
    options.write(true).create(true).truncate(false);
    #[cfg(unix)]
    {
        use std::os::unix::fs::OpenOptionsExt;
        options.mode(0o600);
    }
    let file = options
        .open(dir.join(format!("{hash}.lock")))
        .map_err(|_| storage::storage())?;
    let meta = file.metadata().map_err(|_| storage::storage())?;
    if !meta.is_file() || storage::is_link(&meta) {
        return Err(storage::storage());
    }
    for _ in 0..LOCK_ATTEMPTS {
        match file.try_lock() {
            Ok(()) => return Ok(Lock::Held(file)),
            Err(TryLockError::WouldBlock) => std::thread::sleep(LOCK_STEP),
            Err(TryLockError::Error(_)) => return Err(storage::storage()),
        }
    }
    Ok(Lock::Busy)
}

/// 既にあるロックファイルが他で保持されているか（作らない・待たない）。開けないときは偽。
fn is_locked(dir: &Path, hash: &str) -> bool {
    let mut options = storage::read_options();
    options.write(true);
    let Ok(file) = options.open(dir.join(format!("{hash}.lock"))) else {
        return false;
    };
    matches!(file.try_lock(), Err(TryLockError::WouldBlock))
}

enum Loaded {
    Fresh,
    State(Box<State>),
    /// 形式の誤り・上限超過の大きさ・schema が0などこの版で解釈できない形。
    Corrupt,
    /// この版より新しい schema の状態。作り直さず、書き込まずに拒否だけ返す。
    Newer,
}

/// 書込みの途中で止まって残った、この状態の一時ファイル（`.post-guard-<hash>-*.tmp`）のうち、
/// リンクでない通常ファイルだけを消す。排他を取った状態で呼ぶ（別のユーザー名の書込み中のものを
/// 消さないため、名前にハッシュを含むものだけを対象にする）。
fn remove_temporaries(dir: &Path, hash: &str) {
    let Ok(entries) = fs::read_dir(dir) else {
        return;
    };
    let prefix = format!(".post-guard-{hash}-");
    for entry in entries.flatten() {
        let name = entry.file_name();
        let name = name.to_string_lossy();
        if !(name.starts_with(&prefix) && name.ends_with(".tmp")) {
            continue;
        }
        let path = entry.path();
        if fs::symlink_metadata(&path).is_ok_and(|meta| meta.is_file() && !storage::is_link(&meta))
        {
            let _ = fs::remove_file(&path);
        }
    }
}

fn state_path(dir: &Path, hash: &str) -> PathBuf {
    dir.join(format!("{hash}.json"))
}

/// 状態の読み込み。無ければ Fresh。リンク・通常ファイル以外・読めないときは Err（fail-closed）。
fn load(dir: &Path, hash: &str) -> Result<Loaded> {
    let path = state_path(dir, hash);
    let meta = match fs::symlink_metadata(&path) {
        Ok(meta) => meta,
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => return Ok(Loaded::Fresh),
        Err(_) => return Err(storage::storage()),
    };
    if !meta.is_file() || storage::is_link(&meta) {
        return Err(storage::storage());
    }
    if meta.len() > MAX_STATE_BYTES {
        return Ok(Loaded::Corrupt);
    }
    let bytes = storage::bounded_read(&path)?;
    let newer = serde_json::from_slice::<Value>(&bytes)
        .ok()
        .and_then(|value| value["schema"].as_u64())
        .is_some_and(|schema| schema > u64::from(SCHEMA));
    if newer {
        return Ok(Loaded::Newer);
    }
    Ok(match serde_json::from_slice::<State>(&bytes) {
        Ok(state) if state.is_valid() => Loaded::State(Box::new(state)),
        _ => Loaded::Corrupt,
    })
}

/// 同じフォルダーの一時ファイル（本人限定）へ書いてから置き換える。置換先が通常ファイル以外なら書かない。
fn write_state(dir: &Path, hash: &str, state: &State) -> Result<()> {
    let bytes = serde_json::to_vec(state).map_err(|_| storage::storage())?;
    let destination = state_path(dir, hash);
    match fs::symlink_metadata(&destination) {
        Ok(meta) if meta.is_file() && !storage::is_link(&meta) => {}
        Ok(_) => return Err(storage::storage()),
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => {}
        Err(_) => return Err(storage::storage()),
    }
    let temporary = dir.join(format!(
        ".post-guard-{hash}-{:016x}.tmp",
        rand::random::<u64>()
    ));
    let written = (|| -> Result<()> {
        let mut file = storage::new_private_file(&temporary)?;
        file.write_all(&bytes).map_err(|_| storage::storage())?;
        file.sync_all().map_err(|_| storage::storage())?;
        drop(file);
        fs::rename(&temporary, &destination).map_err(|_| storage::storage())
    })();
    if written.is_err() {
        let _ = fs::remove_file(&temporary);
    }
    written
}

// ---- 取得・完了 ----

/// 送信前に取得した、同じユーザー名の投稿の排他と状態。`finish`・`release` を呼ばずに破棄すると
/// `inFlight` が残り、次の取得が `interrupted` として冷却をかける。
pub(crate) struct Guard {
    _lock: File,
    dir: PathBuf,
    hash: String,
    state: State,
    rules: Rules,
}

/// 冷却の有無を見て、送ってよければ `inFlight` を書き込んで Guard を返す。
fn acquire_at(
    root: &Path,
    user_name: &str,
    label: &str,
    now: u64,
    rules: Rules,
) -> std::result::Result<Guard, Refusal> {
    if user_name.trim().is_empty() {
        return Err(unavailable());
    }
    let dir = directory(root, true)
        .ok()
        .flatten()
        .ok_or_else(unavailable)?;
    let hash = key_hash(user_name.trim());
    let file = match lock(&dir, &hash) {
        Ok(Lock::Held(file)) => file,
        Ok(Lock::Busy) => {
            return Err(Refusal::Pause(Pause {
                reason: "post_in_progress".to_owned(),
                until: now.saturating_add(rules.secs(1)),
                now,
            }));
        }
        Err(_) => return Err(unavailable()),
    };
    remove_temporaries(&dir, &hash);
    let corrupt;
    let mut state = match load(&dir, &hash) {
        Ok(Loaded::Newer) => {
            // 新しい版が書いた状態は読み解けないので、上書きせず、書き込まずに拒否だけ返す。
            return Err(Refusal::Pause(Pause {
                reason: "guard_state_reset".to_owned(),
                until: now.saturating_add(rules.secs(NEWER_SCHEMA_MINUTES)),
                now,
            }));
        }
        Ok(Loaded::State(state)) => {
            corrupt = false;
            *state
        }
        Ok(Loaded::Fresh) => {
            corrupt = false;
            State::new(label, now)
        }
        Ok(Loaded::Corrupt) => {
            corrupt = true;
            State::new(label, now)
        }
        Err(_) => return Err(unavailable()),
    };
    label.clone_into(&mut state.account);
    fix_clock(&mut state, now, rules);
    decay_strikes(&mut state, now, rules);
    // 読めない状態の作り直しと前回の中断は、履歴に残すだけで冷却にしない。
    if corrupt {
        state.push_event(guard_event(now, "guard_state_reset"));
    }
    if state.in_flight.take().is_some() {
        state.push_event(guard_event(now, "interrupted"));
    }
    state.updated_at = now;
    let paused = state.active_cooldown(now).cloned();
    if paused.is_none() {
        state.cooldown = None;
        state.in_flight = Some(InFlight { started_at: now });
    }
    // 冷却中の書き込み失敗は、拒否が変わらないので無視する。送信前の書き込み失敗は止める。
    let written = write_state(&dir, &hash, &state);
    if let Some(cooldown) = paused {
        return Err(Refusal::Pause(Pause {
            reason: cooldown.reason,
            until: cooldown.until,
            now,
        }));
    }
    written.map_err(|_| unavailable())?;
    Ok(Guard {
        _lock: file,
        dir,
        hash,
        state,
        rules,
    })
}

impl Guard {
    fn save(&mut self, now: u64) {
        self.state.updated_at = now;
        // 書けなければ `inFlight` が残り、次の取得が interrupted として扱う。
        let _ = write_state(&self.dir, &self.hash, &self.state);
    }

    /// 結果を記録して `inFlight` を消す。記録しない結果（X まで届いていない・取り消し）は履歴も残さない。
    /// 冷却は X の制限の拒否だけで始まる・延びる。そのときだけ、その冷却を返す。
    fn finish_at(mut self, verdict: &Verdict, now: u64) -> Option<Pause> {
        self.state.in_flight = None;
        let rules = self.rules;
        let state = &mut self.state;
        decay_strikes(state, now, rules);
        if !verdict.record {
            self.save(now);
            return None;
        }
        state.last_attempt_at = Some(now);
        if !verdict.candidates.is_empty() {
            state.strikes = state.strikes.saturating_add(1).min(MAX_STRIKES);
            state.last_strike_at = Some(now);
        }
        if verdict.success {
            state.strikes = 0;
            state.last_strike_at = None;
        }
        if let Some((reason, secs)) = longest(&verdict.candidates, rules) {
            merge_cooldown(state, reason, secs, now, rules);
        }
        let mut event = verdict.event.clone();
        event.at = now;
        state.push_event(event);
        let pause = state.active_cooldown(now).map(|cooldown| Pause {
            reason: cooldown.reason.clone(),
            until: cooldown.until,
            now,
        });
        self.save(now);
        pause.filter(|_| !verdict.success)
    }

    /// 記録せずに `inFlight` だけ消して放す（投稿前の失敗・取り消し）。
    fn release_at(mut self, now: u64) {
        self.state.in_flight = None;
        self.save(now);
    }
}

/// 送信前に呼ぶ。冷却中・送信中は `POST_COOLDOWN`、保存先が使えなければ `POST_GUARD_UNAVAILABLE`。
/// ガードが無効（試験用ビルドの既定）なら None。`root` は状態ルート、`user_name` は X のユーザー名、
/// `label` は状態に残す設定名（ユーザー名と一致するときは `<user>`）。
pub(crate) async fn acquire(
    root: Option<&Path>,
    user_name: &str,
    label: &str,
) -> Result<Option<Guard>> {
    let Some(rules) = active_rules() else {
        return Ok(None);
    };
    let Some(root) = root else {
        return Err(Refusal::Unavailable.into_error());
    };
    let (root, user_name, label) = (root.to_path_buf(), user_name.to_owned(), label.to_owned());
    let task = tokio::task::spawn_blocking(move || {
        acquire_at(&root, &user_name, &label, now_secs(), rules)
    });
    match task.await {
        Ok(Ok(guard)) => Ok(Some(guard)),
        Ok(Err(refusal)) => Err(refusal.into_error()),
        Err(_) => Err(Refusal::Unavailable.into_error()),
    }
}

/// 読み取り専用の確認（AI の汎用操作が、冷却中・送信中は Chrome に触れないための検査）。
/// 状態を書かず、排他も取らない。X の制限による冷却中・送信中・新しい版の状態なら `POST_COOLDOWN`
/// （保存先が使えなければ `POST_GUARD_UNAVAILABLE`）。中断の後・読めない状態は止めない。ガードが無効（試験用ビルドの既定）なら常に通す。
pub(crate) async fn check_open(root: Option<&Path>, user_name: &str) -> Result<()> {
    let Some(rules) = active_rules() else {
        return Ok(());
    };
    let Some(root) = root else {
        return Err(Refusal::Unavailable.into_error());
    };
    let (root, user_name) = (root.to_path_buf(), user_name.to_owned());
    let task =
        tokio::task::spawn_blocking(move || check_open_at(&root, &user_name, now_secs(), rules));
    match task.await {
        Ok(Ok(())) => Ok(()),
        Ok(Err(refusal)) => Err(refusal.into_error()),
        Err(_) => Err(Refusal::Unavailable.into_error()),
    }
}

fn check_open_at(
    root: &Path,
    user_name: &str,
    now: u64,
    rules: Rules,
) -> std::result::Result<(), Refusal> {
    let dir = match directory(root, false) {
        Ok(Some(dir)) => dir,
        Ok(None) => return Ok(()),
        Err(_) => return Err(unavailable()),
    };
    let hash = key_hash(user_name.trim());
    let pause = |reason: &str, seconds: u64| {
        Refusal::Pause(Pause {
            reason: reason.to_owned(),
            until: now.saturating_add(rules.scale_secs(seconds)),
            now,
        })
    };
    if is_locked(&dir, &hash) {
        return Err(pause("post_in_progress", 60));
    }
    match load(&dir, &hash) {
        Ok(Loaded::Fresh) => Ok(()),
        // 読めない状態は作り直して進める（冷却にしない）。新しい版の状態は、上書きしないために拒否のままにする。
        Ok(Loaded::Corrupt) => Ok(()),
        Ok(Loaded::Newer) => Err(pause("guard_state_reset", NEWER_SCHEMA_MINUTES * 60)),
        Ok(Loaded::State(state)) => match state.active_cooldown(now) {
            Some(cooldown) => Err(Refusal::Pause(Pause {
                reason: cooldown.reason.clone(),
                until: cooldown.until,
                now,
            })),
            None => Ok(()),
        },
        Err(_) => Err(unavailable()),
    }
}

/// 投稿の結果を記録して排他を放す。冷却が始まった・延びたエラーには、理由と再開の目安を足す。
pub(crate) async fn finish(guard: Option<Guard>, result: Result<Value>) -> Result<Value> {
    let Some(guard) = guard else {
        return result;
    };
    let verdict = judge(&result);
    let pause = tokio::task::spawn_blocking(move || guard.finish_at(&verdict, now_secs()))
        .await
        .ok()
        .flatten();
    match (result, pause) {
        (Err(mut error), Some(pause)) => {
            pause.annotate(&mut error);
            Err(error)
        }
        (result, _) => result,
    }
}

/// 記録せずに排他を放す（ブラウザの起動の失敗など、投稿の作成まで進まなかったとき）。
pub(crate) async fn release(guard: Option<Guard>) {
    if let Some(guard) = guard {
        let _ = tokio::task::spawn_blocking(move || guard.release_at(now_secs())).await;
    }
}

// ---- 一覧・解除（U2b の CLI 向け。データだけを返す） ----

/// 一覧に出す状態の区分。
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Status {
    /// 冷却中でない。
    Clear,
    /// 冷却中（`reason`・`until`・`remaining_secs`）。
    Paused,
    /// 別のプロセスが送信中（排他を保持している）。
    Sending,
    /// 前回が `finish` なしで終わった（次の投稿の取得で履歴に残して消す。冷却は付かない）。
    Interrupted,
    /// 読めない・形式が不正（次の投稿の取得で状態を作り直す。冷却は付かない）。
    Unreadable,
}

/// 1ユーザー名分の状態の一覧用データ。
#[derive(Clone, Debug)]
pub(crate) struct Entry {
    /// 状態ファイルのパス。
    pub(crate) path: PathBuf,
    /// 状態に残した設定名（ユーザー名と一致するときは `<user>`）。読めないときは None。
    pub(crate) account: Option<String>,
    pub(crate) status: Status,
    pub(crate) reason: Option<String>,
    /// 冷却の期限（UTC のエポック秒）。
    pub(crate) until: Option<u64>,
    pub(crate) remaining_secs: u64,
    pub(crate) strikes: u32,
    pub(crate) last_attempt_at: Option<u64>,
    pub(crate) updated_at: Option<u64>,
    pub(crate) history: Vec<Event>,
}

fn hash_of(path: &Path) -> Option<String> {
    let name = path.file_name()?.to_str()?;
    let stem = name.strip_suffix(".json")?;
    (stem.len() == 64 && stem.bytes().all(|b| b.is_ascii_hexdigit())).then(|| stem.to_owned())
}

/// 状態ファイルの一覧（パス順）。フォルダーが無ければ空。
fn state_files(root: &Path) -> Result<(Option<PathBuf>, Vec<(String, PathBuf)>)> {
    let Some(dir) = directory(root, false)? else {
        return Ok((None, Vec::new()));
    };
    let mut files: Vec<(String, PathBuf)> = fs::read_dir(&dir)
        .map_err(|_| storage::storage())?
        .filter_map(|item| {
            let path = item.ok()?.path();
            Some((hash_of(&path)?, path))
        })
        .collect();
    files.sort();
    Ok((Some(dir), files))
}

fn entry_of(path: PathBuf, loaded: Result<Loaded>, locked: bool, now: u64) -> Entry {
    let empty = |status| Entry {
        path: path.clone(),
        account: None,
        status,
        reason: None,
        until: None,
        remaining_secs: 0,
        strikes: 0,
        last_attempt_at: None,
        updated_at: None,
        history: Vec::new(),
    };
    let Ok(Loaded::State(state)) = loaded else {
        return empty(Status::Unreadable);
    };
    let paused = state.active_cooldown(now);
    let (status, reason) = match (locked, paused, state.in_flight.is_some()) {
        (true, _, _) => (Status::Sending, None),
        (false, _, true) => (Status::Interrupted, Some("interrupted".to_owned())),
        (false, Some(cooldown), false) => (Status::Paused, Some(cooldown.reason.clone())),
        (false, None, false) => (Status::Clear, None),
    };
    Entry {
        status,
        reason: paused.map(|c| c.reason.clone()).or(reason),
        until: paused.map(|cooldown| cooldown.until),
        remaining_secs: paused.map_or(0, |cooldown| cooldown.until - now),
        account: Some(state.account.clone()),
        strikes: state.strikes,
        last_attempt_at: state.last_attempt_at,
        updated_at: Some(state.updated_at),
        history: state.history.clone(),
        ..empty(status)
    }
}

fn list_at(root: &Path, now: u64) -> Result<Vec<Entry>> {
    let (dir, files) = state_files(root)?;
    let Some(dir) = dir else {
        return Ok(Vec::new());
    };
    Ok(files
        .into_iter()
        .map(|(hash, path)| {
            let locked = is_locked(&dir, &hash);
            let loaded = load(&dir, &hash);
            entry_of(path, loaded, locked, now)
        })
        .collect())
}

/// 全ユーザー名の状態の一覧（ロックは取らず、送信中かどうかだけ調べる）。
pub(crate) fn list(root: &Path) -> Result<Vec<Entry>> {
    list_at(root, now_secs())
}

/// 解除の対象。
#[derive(Clone, Copy, Debug)]
pub(crate) enum Target<'a> {
    /// すべて（読めない状態も作り直す）。
    All,
    /// X のユーザー名（大文字小文字を無視）。設定名で指定されたときは、呼び出し側が設定ファイルから
    /// ユーザー名を引いてここへ渡す（状態に残る設定名は `<user>` に伏せられ、別のアカウントとも重なりうるため、
    /// 設定名では照合しない）。
    UserName(&'a str),
}

/// 解除の結果。
#[derive(Clone, Debug, Default)]
pub(crate) struct ClearReport {
    /// 解除した状態（解除前に冷却中・interrupted・読めない状態だったかを `was_paused` で示す）。
    pub(crate) cleared: Vec<Cleared>,
    /// 送信中（ロックが取れない）で解除できなかった状態ファイル。
    pub(crate) busy: Vec<PathBuf>,
    /// ロック・読み込み・書込みの失敗で解除できなかった状態ファイル（残りは続けて解除する）。
    pub(crate) failed: Vec<PathBuf>,
}

#[derive(Clone, Debug)]
pub(crate) struct Cleared {
    pub(crate) account: Option<String>,
    pub(crate) was_paused: bool,
}

enum ClearOne {
    Cleared(Cleared),
    /// 対象外（状態が無い）。
    Skipped,
    /// 送信中でロックが取れない。
    Busy,
}

fn clear_one(dir: &Path, hash: &str, now: u64) -> Result<ClearOne> {
    let Lock::Held(_held) = lock(dir, hash)? else {
        return Ok(ClearOne::Busy);
    };
    remove_temporaries(dir, hash);
    let (mut state, was_paused, account) = match load(dir, hash)? {
        Loaded::State(state) => {
            let paused = state.active_cooldown(now).is_some() || state.in_flight.is_some();
            let account = Some(state.account.clone());
            (*state, paused, account)
        }
        Loaded::Corrupt | Loaded::Newer => (State::new("<unknown>", now), true, None),
        Loaded::Fresh => return Ok(ClearOne::Skipped),
    };
    state.cooldown = None;
    state.in_flight = None;
    state.strikes = 0;
    state.last_strike_at = None;
    state.updated_at = now;
    state.push_event(guard_event(now, "cleared"));
    write_state(dir, hash, &state)?;
    Ok(ClearOne::Cleared(Cleared {
        account,
        was_paused,
    }))
}

fn clear_at(root: &Path, target: Target, now: u64) -> Result<ClearReport> {
    let (dir, files) = state_files(root)?;
    let mut report = ClearReport::default();
    let Some(dir) = dir else {
        return Ok(report);
    };
    let wanted = match target {
        Target::UserName(name) => Some(key_hash(name.trim())),
        _ => None,
    };
    for (hash, path) in files {
        if wanted.as_ref().is_some_and(|wanted| *wanted != hash) {
            continue;
        }
        match clear_one(&dir, &hash, now) {
            Ok(ClearOne::Cleared(cleared)) => report.cleared.push(cleared),
            Ok(ClearOne::Busy) => report.busy.push(path),
            Ok(ClearOne::Skipped) => {}
            Err(_) => report.failed.push(path),
        }
    }
    Ok(report)
}

/// 冷却・strikes・`inFlight` を解除する（履歴と最後の試行は残す）。送信中でロックが取れない状態は
/// `busy` に入れて解除しない。1件の失敗は `failed` に入れて残りを続ける。状態フォルダー自体が使えないときは Err。
pub(crate) fn clear(root: &Path, target: Target) -> Result<ClearReport> {
    clear_at(root, target, now_secs())
}

#[cfg(test)]
mod tests {
    use super::*;

    const R: Rules = Rules::PRODUCTION;
    const NOW: u64 = 1_800_000_000;
    const MIN: u64 = 60;
    /// 冷却の結合の試験で使う短い長さ（秒）。
    const GAP: u64 = 30;
    const HOUR: u64 = 3600;

    struct Temp(PathBuf);
    impl Temp {
        fn new() -> Self {
            let path = std::env::temp_dir().join(format!(
                "plumivox-post-guard-{:016x}",
                rand::random::<u64>()
            ));
            fs::create_dir_all(&path).unwrap();
            Temp(path)
        }
    }
    impl Drop for Temp {
        fn drop(&mut self) {
            let _ = fs::remove_dir_all(&self.0);
        }
    }

    fn api_error(code: &str, details: Value) -> Result<Value> {
        Err(AppError::new(code, "x").with_details(details))
    }

    fn post_error(code: &str, reasons: &[&str], extra: Value) -> Result<Value> {
        let mut details = json!({"stage":"post_creation","postAttempted":true,"uploadAttempts":0,
            "rejectionReasons":reasons});
        for (key, value) in extra.as_object().into_iter().flatten() {
            details[key] = value.clone();
        }
        api_error(code, details)
    }

    fn outcome(result: &Result<Value>) -> Option<(&'static str, u64)> {
        longest(&judge(result).candidates, R)
    }

    #[test]
    fn rules_table_picks_the_expected_cooldown() {
        let cases: Vec<(Result<Value>, Option<(&str, u64)>)> = vec![
            // 成功・成否不明には冷却を付けない。
            (Ok(json!({})), None),
            (post_error("POST_UNCERTAIN", &[], json!({})), None),
            (
                post_error("API_REJECTED", &["post_id_missing"], json!({})),
                None,
            ),
            (
                post_error("API_REJECTED", &["rate_limit"], json!({})),
                Some(("rate_limit", 15 * MIN)),
            ),
            (
                post_error(
                    "API_REJECTED",
                    &["automation_suspected"],
                    json!({"xErrorCode":226}),
                ),
                Some(("automation_suspected", 3 * HOUR)),
            ),
            (
                post_error("API_REJECTED", &["daily_limit"], json!({})),
                Some(("daily_limit", 6 * HOUR)),
            ),
            (
                post_error("API_REJECTED", &["account_locked"], json!({})),
                Some(("account_locked", 24 * HOUR)),
            ),
            (
                post_error("API_REJECTED", &["account_suspended"], json!({})),
                Some(("account_locked", 24 * HOUR)),
            ),
            // 重複（187）・分類できない拒否には冷却を付けない。
            (
                post_error("API_REJECTED", &["duplicate"], json!({"xRejected":true})),
                None,
            ),
            (
                post_error("API_REJECTED", &["unknown"], json!({"xRejected":true})),
                None,
            ),
            // クリックも画像の送信もしていない失敗（`postAttempted: false`）は冷却に入れない。
            (
                post_error("API_REJECTED", &["unknown"], json!({"postAttempted":false})),
                None,
            ),
            // X の 401（authentication）は冷却の規則に当たらないので冷却しない。
            (
                post_error(
                    "API_HTTP_ERROR",
                    &["authentication"],
                    json!({"httpStatus":401,"xRejected":true}),
                ),
                None,
            ),
            (
                post_error("API_HTTP_ERROR", &["rate_limit"], json!({"httpStatus":429})),
                Some(("rate_limit", 15 * MIN)),
            ),
            // 複数の理由は最大を採る。
            (
                post_error("API_REJECTED", &["rate_limit", "daily_limit"], json!({})),
                Some(("daily_limit", 6 * HOUR)),
            ),
            // 画像アップロードの段階: 制限系だけ冷却に入れ、最小間隔は付けない。
            (
                api_error(
                    "API_REJECTED",
                    json!({"stage":"image_upload","postAttempted":false,
                        "rejectionReasons":["automation_suspected"]}),
                ),
                Some(("automation_suspected", 3 * HOUR)),
            ),
            (
                api_error(
                    "API_REJECTED",
                    json!({"stage":"image_upload","postAttempted":false,
                        "rejectionReasons":["media"],"xRejected":true}),
                ),
                None,
            ),
            (
                api_error(
                    "CANCELLED_BEFORE_POST",
                    json!({"stage":"image_upload","postAttempted":false}),
                ),
                None,
            ),
            // X へ画像を送れていないローカルの失敗（uploadAttempts 0）は冷却に入れない。
            (
                api_error(
                    "IMAGE_UPLOAD_FAILED",
                    json!({"stage":"image_upload","postAttempted":false,"uploadAttempts":0}),
                ),
                None,
            ),
            // 画像を送ってからクリック前に止まっても、冷却は付けない。
            (
                api_error(
                    "BROWSER_UNEXPECTED_SCREEN",
                    json!({"stage":"image_upload","postAttempted":false,"uploadAttempts":1}),
                ),
                None,
            ),
        ];
        for (index, (result, expected)) in cases.iter().enumerate() {
            assert_eq!(outcome(result), *expected, "case {index}");
        }
    }

    #[test]
    fn a_stop_after_the_images_were_sent_is_recorded_without_a_cooldown() {
        let sent = api_error(
            "BROWSER_UNEXPECTED_SCREEN",
            json!({"stage":"image_upload","postAttempted":false,"uploadAttempts":1}),
        );
        let verdict = judge(&sent);
        assert!(verdict.record && verdict.candidates.is_empty());
        let not_sent = api_error(
            "BROWSER_UNEXPECTED_SCREEN",
            json!({"stage":"image_upload","postAttempted":false,"uploadAttempts":0}),
        );
        assert!(!judge(&not_sent).record);
    }

    #[test]
    fn cooldown_length_is_fixed_per_reason_and_capped() {
        let result = post_error("API_REJECTED", &["automation_suspected"], json!({}));
        assert_eq!(outcome(&result).unwrap().1, 3 * HOUR);
        let limit = post_error("API_REJECTED", &["rate_limit"], json!({"xRejected":true}));
        assert_eq!(outcome(&limit).unwrap().1, 15 * MIN);
        let locked = post_error("API_REJECTED", &["account_locked"], json!({}));
        assert_eq!(outcome(&locked).unwrap().1, 24 * HOUR);
    }

    #[test]
    fn rate_limit_is_always_a_strike() {
        // 拒否は X からのものだけなので、rate_limit は常に strike（x.com の 429 は `xRejected: true`）。
        let from_x = post_error(
            "API_HTTP_ERROR",
            &["rate_limit"],
            json!({"httpStatus":429,"xRejected":true,"xHttpStatus":429}),
        );
        assert!(!judge(&from_x).candidates.is_empty());
        assert_eq!(outcome(&from_x), Some(("rate_limit", 15 * MIN)));
    }

    #[test]
    fn history_keeps_only_fixed_words() {
        let result = post_error(
            "API_REJECTED",
            &["rate_limit", "Contains Spaces", "secret@user", "x"],
            json!({"xErrorCode":88,"xHttpStatus":429}),
        );
        let event = judge(&result).event;
        assert_eq!(event.reasons, vec!["rate_limit", "x"]);
        assert_eq!(event.x_error_code, Some(88));
        assert_eq!(event.x_http_status, Some(429));
        let odd = api_error("not a code!", json!({}));
        assert_eq!(judge(&odd).event.code, "UNKNOWN");
    }

    #[test]
    fn merge_keeps_the_later_deadline() {
        let mut state = State::new("a", NOW);
        merge_cooldown(&mut state, "daily_limit", 6 * HOUR, NOW, R);
        merge_cooldown(&mut state, "rate_limit", GAP, NOW + MIN, R);
        let cooldown = state.cooldown.clone().unwrap();
        assert_eq!(cooldown.reason, "daily_limit");
        assert_eq!(cooldown.until, NOW + 6 * HOUR);
        // 期限が切れた後は新しい冷却に置き換える。
        merge_cooldown(&mut state, "rate_limit", GAP, NOW + 7 * HOUR, R);
        assert_eq!(state.cooldown.unwrap().reason, "rate_limit");
    }

    #[test]
    fn clock_going_back_resets_the_cooldown_from_now() {
        let mut state = State::new("a", NOW + 10 * HOUR);
        state.cooldown = Some(Cooldown {
            reason: "daily_limit".into(),
            from: NOW + 10 * HOUR,
            until: NOW + 16 * HOUR,
        });
        state.last_attempt_at = Some(NOW + 10 * HOUR);
        fix_clock(&mut state, NOW, R);
        let cooldown = state.cooldown.clone().unwrap();
        assert_eq!((cooldown.from, cooldown.until), (NOW, NOW + 6 * HOUR));
        assert_eq!(state.last_attempt_at, Some(NOW));
        // 未来が120秒未満なら時計の誤差として扱う。
        let mut near = State::new("a", NOW + 100);
        near.cooldown = Some(Cooldown {
            reason: "rate_limit".into(),
            from: NOW + 100,
            until: NOW + 400,
        });
        fix_clock(&mut near, NOW, R);
        assert_eq!(near.cooldown.unwrap().from, NOW + 100);
        // 長すぎる冷却は上限に収める。
        let mut long = State::new("a", NOW);
        long.cooldown = Some(Cooldown {
            reason: "daily_limit".into(),
            from: NOW,
            until: NOW + 100 * HOUR,
        });
        fix_clock(&mut long, NOW, R);
        assert_eq!(long.cooldown.unwrap().until, NOW + 24 * HOUR);
    }

    #[test]
    fn strikes_decay_after_48_hours() {
        let mut state = State::new("a", NOW);
        state.strikes = 3;
        state.last_strike_at = Some(NOW);
        decay_strikes(&mut state, NOW + 47 * HOUR, R);
        assert_eq!(state.strikes, 3);
        decay_strikes(&mut state, NOW + 48 * HOUR, R);
        assert_eq!((state.strikes, state.last_strike_at), (0, None));
    }

    #[test]
    fn test_rules_scale_minutes_to_milliseconds() {
        let fast = Rules { minute_ms: 200 };
        assert_eq!(fast.secs(5), 1);
        assert_eq!(fast.secs(15), 3);
        assert_eq!(fast.secs(0), 1);
    }

    fn acquire_user(root: &Path, now: u64) -> std::result::Result<Guard, Refusal> {
        acquire_at(root, "Some_User", "main", now, R)
    }

    fn pause_of(result: std::result::Result<Guard, Refusal>) -> Pause {
        match result {
            Err(Refusal::Pause(pause)) => pause,
            Err(Refusal::Unavailable) => panic!("unexpected unavailable"),
            Ok(_) => panic!("unexpected acquire"),
        }
    }

    fn read_state(root: &Path) -> State {
        let dir = root.join(DIRECTORY);
        match load(&dir, &key_hash("some_user")).unwrap() {
            Loaded::State(state) => *state,
            _ => panic!("no state"),
        }
    }

    #[test]
    fn a_linked_guard_directory_is_refused_without_writing() {
        let temp = Temp::new();
        let real = temp.0.join("real");
        let root = temp.0.join("state");
        fs::create_dir_all(&real).unwrap();
        fs::create_dir_all(&root).unwrap();
        storage::make_directory_link(&root.join(DIRECTORY), &real);
        assert!(matches!(
            acquire_user(&root, NOW),
            Err(Refusal::Unavailable)
        ));
        assert_eq!(fs::read_dir(&real).unwrap().count(), 0);
    }

    #[test]
    fn a_safe_ancestor_alias_is_accepted_and_writes_to_the_real_folder() {
        let temp = Temp::new();
        let real = temp.0.join("real-parent");
        let alias = temp.0.join("alias-parent");
        fs::create_dir_all(real.join("state")).unwrap();
        storage::make_directory_link(&alias, &real);
        let guard = acquire_user(&alias.join("state"), NOW).ok().unwrap();
        assert!(read_state(&real.join("state")).in_flight.is_some());
        guard.release_at(NOW + 1);
    }

    #[test]
    fn success_is_recorded_without_a_cooldown() {
        let temp = Temp::new();
        let guard = acquire_user(&temp.0, NOW).ok().unwrap();
        assert!(read_state(&temp.0).in_flight.is_some());
        let verdict = judge(&Ok(json!({})));
        assert!(guard.finish_at(&verdict, NOW + 2).is_none());
        let state = read_state(&temp.0);
        assert!(state.in_flight.is_none() && state.cooldown.is_none());
        assert_eq!(state.last_attempt_at, Some(NOW + 2));
        assert_eq!(state.history.len(), 1);
        assert!(acquire_user(&temp.0, NOW + 3).is_ok());
    }

    #[test]
    fn a_saved_cooldown_of_a_removed_reason_is_ignored() {
        let temp = Temp::new();
        drop(acquire_user(&temp.0, NOW).ok().unwrap());
        let mut state = read_state(&temp.0);
        state.in_flight = None;
        for reason in ["min_interval", "previous_uncertain", "interrupted"] {
            state.cooldown = Some(Cooldown {
                reason: reason.to_owned(),
                from: NOW,
                until: NOW + 5 * MIN,
            });
            write_state(&temp.0.join(DIRECTORY), &key_hash("some_user"), &state).unwrap();
            assert!(acquire_user(&temp.0, NOW + 1).is_ok(), "{reason}");
        }
    }

    #[test]
    fn clearing_one_user_leaves_the_other_users_cooldown() {
        // どちらの状態も設定名は `<user>`（伏せられている）。ユーザー名で選んだほうだけが解除される。
        let temp = Temp::new();
        let verdict = judge(&post_error(
            "API_REJECTED",
            &["automation_suspected"],
            json!({}),
        ));
        for user in ["first_user", "second_user"] {
            let guard = acquire_at(&temp.0, user, "<user>", NOW, R).ok().unwrap();
            guard.finish_at(&verdict, NOW + 1);
        }
        let report = clear_at(&temp.0, Target::UserName("second_user"), NOW + 2).unwrap();
        assert_eq!(report.cleared.len(), 1);
        let status_of = |user: &str| {
            let hash = key_hash(user);
            let entries = list_at(&temp.0, NOW + 3).unwrap();
            let path = state_path(&temp.0.join(DIRECTORY), &hash);
            entries.into_iter().find(|e| e.path == path).unwrap().status
        };
        assert_eq!(status_of("first_user"), Status::Paused);
        assert_eq!(status_of("second_user"), Status::Clear);
    }

    #[test]
    fn same_user_name_in_any_case_shares_one_state() {
        let temp = Temp::new();
        let _held = acquire_at(&temp.0, "SOME_user", "a", NOW, R).ok().unwrap();
        let pause = pause_of(acquire_at(&temp.0, "some_USER", "b", NOW, R));
        assert_eq!(pause.reason, "post_in_progress");
        assert!(pause.retry_after_seconds() >= 1);
    }

    #[test]
    fn two_handles_contend_for_the_lock_and_release_it() {
        let temp = Temp::new();
        let first = acquire_user(&temp.0, NOW).ok().unwrap();
        assert_eq!(
            pause_of(acquire_user(&temp.0, NOW)).reason,
            "post_in_progress"
        );
        first.release_at(NOW + 1);
        let state = read_state(&temp.0);
        assert!(state.in_flight.is_none() && state.history.is_empty());
        assert!(acquire_user(&temp.0, NOW + 2).is_ok());
    }

    #[test]
    fn leftover_in_flight_is_recorded_and_cleared_without_a_cooldown() {
        let temp = Temp::new();
        drop(acquire_user(&temp.0, NOW).ok().unwrap());
        let guard = acquire_user(&temp.0, NOW + 10 * MIN).ok().unwrap();
        let state = read_state(&temp.0);
        assert!(state.cooldown.is_none());
        assert_eq!(state.history.last().unwrap().code, "interrupted");
        guard.release_at(NOW + 10 * MIN + 1);
        assert!(read_state(&temp.0).in_flight.is_none());
    }

    #[test]
    fn rejections_count_strikes_but_keep_the_same_length() {
        let temp = Temp::new();
        let rejection = post_error("API_REJECTED", &["automation_suspected"], json!({}));
        let first = acquire_user(&temp.0, NOW).ok().unwrap();
        let pause = first.finish_at(&judge(&rejection), NOW).unwrap();
        assert_eq!(
            (pause.reason.as_str(), pause.until),
            ("automation_suspected", NOW + 3 * HOUR)
        );
        let second_time = NOW + 3 * HOUR;
        let second = acquire_user(&temp.0, second_time).ok().unwrap();
        let pause = second.finish_at(&judge(&rejection), second_time).unwrap();
        assert_eq!(pause.until, second_time + 3 * HOUR);
        assert_eq!(read_state(&temp.0).strikes, 2);
        // 成功すると strikes が戻る。
        let third_time = second_time + 3 * HOUR;
        let third = acquire_user(&temp.0, third_time).ok().unwrap();
        assert!(
            third
                .finish_at(&judge(&Ok(json!({}))), third_time)
                .is_none()
        );
        assert_eq!(read_state(&temp.0).strikes, 0);
    }

    #[test]
    fn failure_before_the_click_records_nothing() {
        let temp = Temp::new();
        let guard = acquire_user(&temp.0, NOW).ok().unwrap();
        let rejection = post_error("API_REJECTED", &["unknown"], json!({"postAttempted":false}));
        assert!(guard.finish_at(&judge(&rejection), NOW + 1).is_none());
        let state = read_state(&temp.0);
        assert!(state.cooldown.is_none() && state.last_attempt_at.is_none());
        assert!(acquire_user(&temp.0, NOW + 2).is_ok());
    }

    #[test]
    fn corrupt_oversized_or_unknown_state_is_reset_without_a_cooldown() {
        let bodies: Vec<Vec<u8>> = vec![
            b"not json".to_vec(),
            serde_json::to_vec(&json!({"schema":0})).unwrap(),
            vec![b' '; MAX_STATE_BYTES as usize + 1],
        ];
        for body in bodies {
            let temp = Temp::new();
            drop(acquire_user(&temp.0, NOW).ok().unwrap());
            let dir = temp.0.join(DIRECTORY);
            fs::write(state_path(&dir, &key_hash("some_user")), &body).unwrap();
            let guard = acquire_user(&temp.0, NOW + 1).ok().unwrap();
            let state = read_state(&temp.0);
            assert!(state.cooldown.is_none());
            assert_eq!(state.history.last().unwrap().code, "guard_state_reset");
            drop(guard);
        }
    }

    #[test]
    fn newer_schema_state_is_refused_without_being_overwritten() {
        let temp = Temp::new();
        drop(acquire_user(&temp.0, NOW).ok().unwrap());
        let dir = temp.0.join(DIRECTORY);
        let path = state_path(&dir, &key_hash("some_user"));
        let body = serde_json::to_vec(&json!({"schema":SCHEMA + 1,"future":true})).unwrap();
        fs::write(&path, &body).unwrap();
        let pause = pause_of(acquire_user(&temp.0, NOW + 1));
        assert_eq!(pause.reason, "guard_state_reset");
        assert_eq!(pause.until, NOW + 1 + 15 * MIN);
        assert_eq!(fs::read(&path).unwrap(), body);
    }

    #[test]
    fn leftover_temporaries_of_this_state_only_are_removed() {
        let temp = Temp::new();
        drop(acquire_user(&temp.0, NOW).ok().unwrap());
        let dir = temp.0.join(DIRECTORY);
        let hash = key_hash("some_user");
        let mine = dir.join(format!(".post-guard-{hash}-0000000000000001.tmp"));
        let other = dir.join(".post-guard-0000-0000000000000001.tmp");
        fs::write(&mine, b"x").unwrap();
        fs::write(&other, b"x").unwrap();
        let _ = acquire_user(&temp.0, NOW + 20 * MIN);
        assert!(!mine.exists() && other.exists());
    }

    #[test]
    fn unusable_storage_fails_closed() {
        let temp = Temp::new();
        let blocked = temp.0.join(DIRECTORY);
        fs::write(&blocked, b"a file where the folder should be").unwrap();
        assert!(matches!(
            acquire_user(&temp.0, NOW),
            Err(Refusal::Unavailable)
        ));
        assert!(matches!(
            acquire_at(&temp.0, " ", "x", NOW, R),
            Err(Refusal::Unavailable)
        ));
    }

    #[test]
    fn list_and_clear_report_states() {
        let temp = Temp::new();
        let guard = acquire_user(&temp.0, NOW).ok().unwrap();
        let sending = list_at(&temp.0, NOW + 1).unwrap();
        assert_eq!(sending.len(), 1);
        assert_eq!(sending[0].status, Status::Sending);
        let report = clear_at(&temp.0, Target::All, NOW + 1).unwrap();
        assert_eq!((report.cleared.len(), report.busy.len()), (0, 1));
        let rejection = post_error("API_REJECTED", &["automation_suspected"], json!({}));
        guard.finish_at(&judge(&rejection), NOW + 2);
        let paused = list_at(&temp.0, NOW + 3).unwrap();
        assert_eq!(paused[0].status, Status::Paused);
        assert_eq!(paused[0].reason.as_deref(), Some("automation_suspected"));
        assert_eq!(paused[0].remaining_secs, 3 * HOUR - 1);
        assert_eq!(paused[0].account.as_deref(), Some("main"));
        let wrong = clear_at(&temp.0, Target::UserName("someone_else"), NOW + 3).unwrap();
        assert!(wrong.cleared.is_empty() && wrong.busy.is_empty());
        assert_eq!(list_at(&temp.0, NOW + 3).unwrap()[0].status, Status::Paused);
        let by_user = clear_at(&temp.0, Target::UserName(" some_USER "), NOW + 3).unwrap();
        assert_eq!(by_user.cleared.len(), 1);
        assert!(by_user.cleared[0].was_paused);
        assert_eq!(list_at(&temp.0, NOW + 4).unwrap()[0].status, Status::Clear);
        assert!(acquire_user(&temp.0, NOW + 4).is_ok());
    }

    #[test]
    fn one_failing_state_does_not_stop_clearing_the_others() {
        let temp = Temp::new();
        let rejection = post_error("API_REJECTED", &["automation_suspected"], json!({}));
        for user in ["Some_User", "Other_User"] {
            let guard = acquire_at(&temp.0, user, "main", NOW, R).ok().unwrap();
            guard.finish_at(&judge(&rejection), NOW + 1);
        }
        // 片方の状態ファイルを、読めないもの（フォルダー）に差し替える。
        let dir = temp.0.join(DIRECTORY);
        let broken = state_path(&dir, &key_hash("other_user"));
        fs::remove_file(&broken).unwrap();
        fs::create_dir(&broken).unwrap();
        let report = clear_at(&temp.0, Target::All, NOW + 2).unwrap();
        assert_eq!(report.cleared.len() + report.failed.len(), 2, "{report:?}");
        assert_eq!(report.cleared.len(), 1, "{report:?}");
        assert_eq!(report.failed, vec![broken]);
    }
}
