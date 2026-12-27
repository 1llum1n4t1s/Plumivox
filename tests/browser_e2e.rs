//! ブラウザ方式の MCP（`post_tweet`・`check_session`・`list_accounts`・読み取り4ツール）と `plumivox --login` の E2E。
//! MCP サーバー（`plumivox-fixture`）を子プロセスで起動し、Chrome は偽 Chrome（`plumivox-fake-chrome`）にする。
//! 本物の Chrome・X・本物の設定・状態ルートには触れない。
//!
//! - 各ケースは自分の作業フォルダー（`case-NN`）に、状態ルート・設定・偽 Chrome の記録を持つ。ユーザー名はフォルダー名に使わない
//! - 偽 Chrome の場面は、プロファイルの `fake-scenario.txt` に書き、呼び出しの間に書き換える
//! - ケースは互いに独立で、同時に実行する。同時に動かす数は `PLUMIVOX_E2E_JOBS`（未指定なら [`DEFAULT_JOBS`]）
//! - `PLUMIVOX_E2E_CASE` に名前を渡すと、そのケースだけを実行する（0件なら失敗）
//! - 出力先は `PLUMIVOX_BROWSER_E2E_OUTPUT_DIR`（未指定なら一時フォルダー）

mod support;

use std::future::Future;
use std::path::{Path, PathBuf};
use std::pin::Pin;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use anyhow::{Context, ensure};
use plumivox::browser::host::BrowserHost;
use serde_json::{Value, json};
use support::{McpClient, Result, Suite};
use tokio::sync::Semaphore;

/// ケースを登録する（実行は [`Harness::run`]）。ケースの中では `$h` を `&Harness` として使える。
macro_rules! case {
    ($h:ident,$name:expr,$body:block) => {{
        let shared = Arc::clone($h);
        $h.add($name, async move {
            let $h: &Harness = &shared;
            let _ = $h;
            $body;
            Ok(())
        });
    }};
}

#[path = "support/kill.rs"]
mod kill;

mod browser_account_cases;
mod browser_interactive_cases;
mod browser_post_cases;
mod browser_read_cases;

const FAKE_CHROME: &str = env!("CARGO_BIN_EXE_plumivox-fake-chrome");

/// 同時に動かすケースの数の既定値。ケースの時間のほとんどは画面・応答・期限の待ちなので、CPU の数より多くする
const DEFAULT_JOBS: usize = 12;

/// 登録されたケース
struct Case {
    name: String,
    body: Pin<Box<dyn Future<Output = Result<()>> + Send>>,
}

/// 試験全体の入れ物
pub struct Harness {
    suite: Mutex<Suite>,
    output: PathBuf,
    filter: Option<String>,
    jobs: usize,
    cases: Mutex<Vec<Case>>,
    counter: AtomicUsize,
}

impl Harness {
    fn new() -> Result<Self> {
        let suite = Suite::new("PLUMIVOX_BROWSER_E2E_OUTPUT_DIR", "browser")?;
        let output = suite.output().to_path_buf();
        std::fs::create_dir_all(&output)?;
        let jobs = match std::env::var("PLUMIVOX_E2E_JOBS") {
            Ok(value) if !value.is_empty() => value
                .parse()
                .ok()
                .filter(|jobs| (1..=Semaphore::MAX_PERMITS).contains(jobs))
                .context("PLUMIVOX_E2E_JOBS must be a positive integer")?,
            _ => DEFAULT_JOBS,
        };
        Ok(Self {
            suite: Mutex::new(suite),
            output,
            filter: std::env::var("PLUMIVOX_E2E_CASE")
                .ok()
                .filter(|v| !v.is_empty()),
            jobs,
            cases: Mutex::default(),
            counter: AtomicUsize::new(0),
        })
    }

    /// ケースを登録する（`PLUMIVOX_E2E_CASE` で選ばれていないものは捨てる）
    pub fn add(
        &self,
        name: impl Into<String>,
        body: impl Future<Output = Result<()>> + Send + 'static,
    ) {
        let name = name.into();
        if self.filter.as_deref().is_none_or(|f| f == name) {
            let body = Box::pin(body);
            self.cases.lock().unwrap().push(Case { name, body });
        }
    }

    /// 新しい作業フォルダーと設定を作る。`accounts` は（設定名, ユーザー名）。
    pub fn env(&self, accounts: &[(&str, &str)], default: Option<&str>) -> Result<Env> {
        let number = self.counter.fetch_add(1, Ordering::Relaxed) + 1;
        let dir = self.output.join(format!("case-{number:02}"));
        let state = dir.join("state");
        let traces = dir.join("traces");
        std::fs::create_dir_all(&state)?;
        std::fs::create_dir_all(&traces)?;
        let mut section = serde_json::Map::new();
        if let Some(default) = default {
            section.insert("default_account".into(), json!(default));
        }
        for (name, user) in accounts {
            section.insert((*name).into(), json!({"user_name": user}));
        }
        let secrets = dir.join("secrets.json");
        std::fs::write(
            &secrets,
            serde_json::to_vec(&json!({"x_accounts": section}))?,
        )?;
        let png = dir.join("image.png");
        let mut bytes = vec![137, 80, 78, 71, 13, 10, 26, 10];
        bytes.extend_from_slice(&[7u8; 16]);
        std::fs::write(&png, bytes)?;
        Ok(Env {
            dir,
            state,
            traces,
            secrets,
            png,
        })
    }

    /// 登録したケースを、`jobs` 件まで同時に実行し、登録順に結果を記録する
    async fn run(&self) -> Result<()> {
        let cases = std::mem::take(&mut *self.cases.lock().unwrap());
        ensure!(
            !cases.is_empty(),
            "The case filter matched no browser E2E case"
        );
        let slots = Arc::new(Semaphore::new(self.jobs));
        let running: Vec<_> = cases
            .into_iter()
            .map(|Case { name, body }| {
                let slots = Arc::clone(&slots);
                let task = tokio::spawn(async move {
                    let _slot = slots.acquire_owned().await?;
                    let started = Instant::now();
                    let outcome = body.await;
                    Ok::<_, anyhow::Error>((outcome, started.elapsed()))
                });
                (name, task)
            })
            .collect();
        let mut times = vec![];
        for (name, task) in running {
            // 途中で panic したケースも、ほかのケースを止めずに失敗として記録する
            let outcome = match task.await {
                Ok(Ok((outcome, elapsed))) => {
                    times.push((elapsed, name.clone()));
                    outcome
                }
                Ok(Err(error)) => Err(error),
                Err(error) => Err(error).context("The case panicked"),
            };
            self.suite.lock().unwrap().record(&name, outcome);
        }
        times.sort_by_key(|(elapsed, _)| std::cmp::Reverse(*elapsed));
        println!("Slowest browser E2E cases ({} at a time):", self.jobs);
        for (elapsed, name) in times.iter().take(10) {
            println!("  {:.1}s {name}", elapsed.as_secs_f64());
        }
        self.suite.lock().unwrap().finish()
    }
}

/// MCP を起動するときの追加の指定
#[derive(Default, Clone)]
pub struct Opts {
    /// `PLUMIVOX_POST_GUARD_TEST`（1分の代わりにする ms）
    pub guard_minute_ms: Option<&'static str>,
    /// `PLUMIVOX_POST_RESPONSE_WAIT_MS`（既定 1500）
    pub response_wait_ms: Option<&'static str>,
    /// `PLUMIVOX_TEST_HOOKS` の内容
    pub hooks: Option<Value>,
    /// 起動時のアカウント指定（第5引数）
    pub account_arg: Option<&'static str>,
    /// `PLUMIVOX_READ_WAIT_MS`（読み取りの応答待ちの上限。既定 3000。短いと、遅い CI で画面を 2 回読む前に切れる）
    pub read_wait_ms: Option<&'static str>,
    /// `PLUMIVOX_DETAILS_BUDGET_MS`（`get_tweets` 全体の時間。指定がなければ既定の 90 秒）
    pub details_budget_ms: Option<&'static str>,
    /// `PLUMIVOX_BROWSER_SESSION_TTL_MS`（残したタブの無操作の期限。既定 10 分）
    pub session_ttl_ms: Option<&'static str>,
    /// `PLUMIVOX_BROWSER_LOCK_WAIT_MS`（プロファイルのロックを待つ上限）
    pub lock_wait_ms: Option<&'static str>,
    /// `PLUMIVOX_POST_UPLOAD_WAIT_MS`（画像の添付を待つ上限。指定がなければ既定の 60 秒）
    pub upload_wait_ms: Option<&'static str>,
    /// `PLUMIVOX_POST_UPLOAD_GRACE_MS`（upload の要求が見えないまま添付の枠だけが出た状態を、失敗にするまでの猶予。既定 15 秒）
    pub upload_grace_ms: Option<&'static str>,
    /// `PLUMIVOX_FAKE_CHROME_MAX_SECONDS`（偽 Chrome が自分から終わるまでの秒数。既定 90）。プロファイルがまだ無く、
    /// 場面を書けないときに、普通の Chrome のふりを短く終わらせる
    pub fake_chrome_seconds: Option<&'static str>,
    /// `PLUMIVOX_POST_CLICK_LIMIT_MS`（投稿ボタンを押してよい時刻までの上限。指定がなければ既定の 75 秒）
    pub click_limit_ms: Option<&'static str>,
}

/// 1ケースの作業場所
pub struct Env {
    pub dir: PathBuf,
    pub state: PathBuf,
    pub traces: PathBuf,
    pub secrets: PathBuf,
    pub png: PathBuf,
}

impl Env {
    fn host(&self) -> BrowserHost {
        BrowserHost::new(Some(self.state.clone()))
    }

    /// ユーザーのプロファイル（無ければ作る）
    pub fn profile(&self, user: &str) -> Result<PathBuf> {
        Ok(self.host().profile_dir(user)?)
    }

    /// 偽 Chrome の場面を書く（次の起動から有効）
    pub fn scene(&self, user: &str, scene: &str) -> Result<()> {
        let profile = self.profile(user)?;
        let text = if scene.is_empty() {
            format!("user={user}")
        } else {
            format!("{scene},user={user}")
        };
        std::fs::write(profile.join("fake-scenario.txt"), text)?;
        Ok(())
    }

    /// 保留の解除（`post-hold`）
    pub fn release(&self, user: &str) -> Result<()> {
        std::fs::write(self.profile(user)?.join("fake-release.txt"), b"go")?;
        Ok(())
    }

    /// 偽 Chrome の記録（このケースの分。起動をまたいで追記される）
    pub fn trace(&self, user: &str) -> Vec<Value> {
        let key = plumivox::browser::host::profile_key(user);
        std::fs::read(self.traces.join(key).join("cdp-trace.json"))
            .ok()
            .and_then(|b| serde_json::from_slice(&b).ok())
            .unwrap_or_default()
    }

    fn child_env(&self, opts: &Opts) -> Result<Vec<(String, String)>> {
        let mut env = vec![
            ("PLUMIVOX_BROWSER_TEST_CHROME".into(), FAKE_CHROME.into()),
            (
                "PLUMIVOX_BROWSER_E2E_OUTPUT_DIR".into(),
                self.traces.to_string_lossy().into(),
            ),
            (
                "PLUMIVOX_FAKE_CHROME_MAX_SECONDS".into(),
                opts.fake_chrome_seconds.unwrap_or("90").into(),
            ),
            (
                "PLUMIVOX_POST_RESPONSE_WAIT_MS".into(),
                opts.response_wait_ms.unwrap_or("1500").into(),
            ),
            (
                "PLUMIVOX_READ_WAIT_MS".into(),
                opts.read_wait_ms.unwrap_or("3000").into(),
            ),
            ("PLUMIVOX_LANGUAGE".into(), "en".into()),
        ];
        if let Some(ms) = opts.details_budget_ms {
            env.push(("PLUMIVOX_DETAILS_BUDGET_MS".into(), ms.into()));
        }
        if let Some(ms) = opts.session_ttl_ms {
            env.push(("PLUMIVOX_BROWSER_SESSION_TTL_MS".into(), ms.into()));
        }
        if let Some(ms) = opts.click_limit_ms {
            env.push(("PLUMIVOX_POST_CLICK_LIMIT_MS".into(), ms.into()));
        }
        if let Some(ms) = opts.upload_wait_ms {
            env.push(("PLUMIVOX_POST_UPLOAD_WAIT_MS".into(), ms.into()));
        }
        if let Some(ms) = opts.upload_grace_ms {
            env.push(("PLUMIVOX_POST_UPLOAD_GRACE_MS".into(), ms.into()));
        }
        if let Some(ms) = opts.lock_wait_ms {
            env.push(("PLUMIVOX_BROWSER_LOCK_WAIT_MS".into(), ms.into()));
        }
        if let Some(ms) = opts.guard_minute_ms {
            env.push(("PLUMIVOX_POST_GUARD_TEST".into(), ms.into()));
        }
        if let Some(hooks) = &opts.hooks {
            let path = self
                .dir
                .join(format!("hooks-{}.json", rand::random::<u32>()));
            std::fs::write(&path, serde_json::to_vec(hooks)?)?;
            env.push(("PLUMIVOX_TEST_HOOKS".into(), path.to_string_lossy().into()));
        }
        Ok(env)
    }

    /// MCP サーバーを起動する（偽 Chrome・隔離した状態ルート）
    pub async fn spawn(&self, opts: &Opts) -> Result<McpClient> {
        let mut args = vec![
            self.secrets.to_string_lossy().into(),
            self.state.to_string_lossy().into(),
        ];
        if let Some(account) = opts.account_arg {
            args.push(account.into());
        }
        McpClient::spawn_with_env(&args, &self.child_env(opts)?).await
    }

    /// `plumivox --login` を実行する（終了コードを返す）
    pub async fn login(&self, account: &str) -> Result<i32> {
        Ok(self.login_output(account).await?.0)
    }

    /// `login` と同じで、終了コードに加えて標準出力・標準エラーも返す。
    pub async fn login_output(&self, account: &str) -> Result<(i32, String, String)> {
        let mut command = tokio::process::Command::new(env!("CARGO_BIN_EXE_plumivox"));
        #[cfg(windows)]
        command.creation_flags(0x0800_0000);
        command
            .arg("--login")
            .arg("--account")
            .arg(account)
            .env_remove("PLUMIVOX_DEFAULT_ACCOUNT")
            .env("PLUMIVOX_SECRETS_FILE", &self.secrets)
            .env("PLUMIVOX_STATE_DIR", &self.state)
            .env("PLUMIVOX_BROWSER_TEST_CHROME", FAKE_CHROME)
            .env("PLUMIVOX_BROWSER_E2E_OUTPUT_DIR", &self.traces)
            .env("PLUMIVOX_FAKE_CHROME_MAX_SECONDS", "60")
            .env("PLUMIVOX_LANGUAGE", "en")
            .stdin(std::process::Stdio::null())
            .kill_on_drop(true);
        let output = tokio::time::timeout(Duration::from_secs(90), command.output())
            .await
            .context("plumivox --login did not finish")?
            .context("Cannot run plumivox --login")?;
        Ok((
            output.status.code().unwrap_or(-1),
            String::from_utf8_lossy(&output.stdout).into_owned(),
            String::from_utf8_lossy(&output.stderr).into_owned(),
        ))
    }

    /// 端末の Ctrl+C を模す（Unix 限定）。`plumivox --login` を別のプロセスグループで起動し、偽 Chrome が印を持ったら、
    /// そのグループ全体へ SIGINT を送る。返すのは終了コード・標準出力・標準エラー・偽 Chrome の pid と、
    /// 終了の後も偽 Chrome が生きていたか。偽 Chrome はここで片付ける
    #[cfg(unix)]
    pub async fn login_interrupted(
        &self,
        account: &str,
        profile: &Path,
    ) -> Result<(i32, String, String, i32, bool)> {
        let mut command = tokio::process::Command::new(env!("CARGO_BIN_EXE_plumivox"));
        command
            .arg("--login")
            .arg("--account")
            .arg(account)
            .env_remove("PLUMIVOX_DEFAULT_ACCOUNT")
            .env("PLUMIVOX_SECRETS_FILE", &self.secrets)
            .env("PLUMIVOX_STATE_DIR", &self.state)
            .env("PLUMIVOX_BROWSER_TEST_CHROME", FAKE_CHROME)
            .env("PLUMIVOX_BROWSER_E2E_OUTPUT_DIR", &self.traces)
            .env("PLUMIVOX_FAKE_CHROME_MAX_SECONDS", "60")
            .env("PLUMIVOX_LANGUAGE", "en")
            .stdin(std::process::Stdio::null())
            .stdout(std::process::Stdio::piped())
            .stderr(std::process::Stdio::piped())
            .process_group(0)
            .kill_on_drop(true);
        let child = command.spawn().context("Cannot run plumivox --login")?;
        let group = i32::try_from(child.id().context("No pid")?)?;
        // 偽 Chrome が印（SingletonLock -> fake-host-<pid>）を持つまで待つ。
        let lock = profile.join("SingletonLock");
        let mut chrome = 0;
        for _ in 0..300 {
            chrome = std::fs::read_link(&lock)
                .ok()
                .and_then(|t| t.to_string_lossy().rsplit('-').next()?.parse::<i32>().ok())
                .unwrap_or(0);
            if chrome > 0 {
                break;
            }
            tokio::time::sleep(Duration::from_millis(100)).await;
        }
        // 以降、どこで失敗しても偽 Chrome を片付ける
        let guard = FakeChromeGuard {
            pid: chrome,
            lock: lock.clone(),
        };
        ensure!(chrome > 0, "The fake Chrome did not start");
        // Chrome の起動の後に待ち（取消の合図の待ち）へ入るので、少し置いてから送る。
        tokio::time::sleep(Duration::from_millis(500)).await;
        // SAFETY: 自分が作ったプロセスグループへ SIGINT を送るだけ
        ensure!(
            unsafe { libc::kill(-group, libc::SIGINT) } == 0,
            "Cannot signal the process group"
        );
        let output = tokio::time::timeout(Duration::from_secs(30), child.wait_with_output())
            .await
            .context("plumivox --login did not finish after SIGINT")?
            .context("Cannot wait for plumivox --login")?;
        tokio::time::sleep(Duration::from_millis(500)).await;
        // SAFETY: シグナル 0 は存在確認だけ
        let survived = unsafe { libc::kill(chrome, 0) } == 0;
        // 偽 Chrome の片付け（pid は印から読んだ、この試験が起動したもの。まだ印が同じ pid を指すときだけ止める）
        drop(guard);
        for _ in 0..50 {
            // SAFETY: シグナル 0 は存在確認だけ
            if unsafe { libc::kill(chrome, 0) } != 0 {
                break;
            }
            tokio::time::sleep(Duration::from_millis(100)).await;
        }
        Ok((
            output.status.code().unwrap_or(-1),
            String::from_utf8_lossy(&output.stdout).into_owned(),
            String::from_utf8_lossy(&output.stderr).into_owned(),
            chrome,
            survived,
        ))
    }
}

/// `--login` の試験が起動した偽 Chrome の片付け。Drop で、印（`SingletonLock`）がまだ同じ pid を指し、
/// そのプロセスが生きているときだけ SIGKILL を送る（pid の使い回しで無関係のプロセスを止めない）
#[cfg(unix)]
struct FakeChromeGuard {
    pid: i32,
    lock: PathBuf,
}

#[cfg(unix)]
impl Drop for FakeChromeGuard {
    fn drop(&mut self) {
        let still_ours = std::fs::read_link(&self.lock)
            .ok()
            .and_then(|t| t.to_string_lossy().rsplit('-').next()?.parse::<i32>().ok())
            == Some(self.pid);
        // SAFETY: シグナル 0 は存在確認だけ
        if self.pid > 0 && still_ours && unsafe { libc::kill(self.pid, 0) } == 0 {
            // SAFETY: 印が今も指している、この試験が起動した偽 Chrome だけへ送る
            unsafe { libc::kill(self.pid, libc::SIGKILL) };
        }
    }
}

/// ツール呼び出しの結果（`error` 付きの失敗か、成功値）
pub struct Out {
    pub is_error: bool,
    pub v: Value,
}

impl Out {
    pub fn error(&self) -> &Value {
        &self.v["error"]
    }
}

pub fn parse(result: &Value) -> Result<Out> {
    let v = if let Some(v) = result.get("structuredContent") {
        v.clone()
    } else {
        let text = result["content"]
            .as_array()
            .context("Missing content")?
            .iter()
            .filter_map(|i| i["text"].as_str())
            .collect::<Vec<_>>()
            .join("\n");
        serde_json::from_str(&text)?
    };
    Ok(Out {
        is_error: result["isError"] == true,
        v,
    })
}

pub async fn call(c: &McpClient, name: &str, args: Value) -> Result<Out> {
    parse(&c.call_tool(name, args).await?)
}

/// 呼び出しが成功することを求める
pub async fn call_ok(c: &McpClient, name: &str, args: Value) -> Result<Value> {
    let out = call(c, name, args).await?;
    ensure!(!out.is_error, "Unexpected failure: {}", out.v);
    Ok(out.v)
}

/// 呼び出しが失敗することを求め、`error` を返す
pub async fn call_err(c: &McpClient, name: &str, args: Value) -> Result<Value> {
    let out = call(c, name, args).await?;
    ensure!(out.is_error, "Unexpected success: {}", out.v);
    ensure!(
        out.v["error"]["code"].is_string() && out.v["error"]["message"].is_string(),
        "Missing error code/message: {}",
        out.v
    );
    Ok(out.v["error"].clone())
}

/// 条件が成り立つまで待つ（上限つき）
pub async fn eventually<F: FnMut() -> bool>(what: &str, mut condition: F) -> Result<()> {
    let deadline = tokio::time::Instant::now() + Duration::from_secs(30);
    while !condition() {
        ensure!(
            tokio::time::Instant::now() < deadline,
            "Timed out waiting for {what}"
        );
        tokio::time::sleep(Duration::from_millis(50)).await;
    }
    Ok(())
}

/// 投稿ボタンの座標への mousePressed の回数
pub fn post_clicks(trace: &[Value]) -> usize {
    trace
        .iter()
        .filter(|e| e["method"] == "Input.dispatchMouseEvent")
        .filter(|e| {
            let p = &e["params"];
            let x = p["x"].as_f64().unwrap_or(-1.0);
            let y = p["y"].as_f64().unwrap_or(-1.0);
            p["type"] == "mousePressed"
                && (600.0..=680.0).contains(&x)
                && (200.0..=240.0).contains(&y)
        })
        .count()
}

/// Escape キーを押した回数（rawKeyDown）
pub fn escapes(trace: &[Value]) -> usize {
    trace
        .iter()
        .filter(|e| e["method"] == "Input.dispatchKeyEvent")
        .filter(|e| e["params"]["key"] == "Escape" && e["params"]["type"] == "rawKeyDown")
        .count()
}

/// 記録のうち、CDP メソッドの要求の数
pub fn cdp_calls(trace: &[Value]) -> usize {
    trace.iter().filter(|e| e["method"].is_string()).count()
}

pub fn launches(trace: &[Value]) -> usize {
    trace.iter().filter(|e| e["event"] == "launch").count()
}

pub fn has_method(trace: &[Value], method: &str) -> bool {
    trace.iter().any(|e| e["method"] == method)
}

pub fn path_str(path: &Path) -> String {
    path.to_string_lossy().into_owned()
}

#[tokio::test(flavor = "multi_thread")]
async fn browser_e2e() -> Result<()> {
    let h = Arc::new(Harness::new()?);
    browser_post_cases::run(&h);
    browser_read_cases::run(&h);
    browser_interactive_cases::run(&h);
    browser_account_cases::run(&h);
    h.run().await
}
