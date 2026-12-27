//! MCP の `post_tweet`・`check_session`・`list_accounts`・`plumivox --login` の試験（偽 Chrome）。
//! 冷却ガードの 9 ケース（旧 twitterapi.io 版）は、プロキシの行を除いた 8 ケースを新しい規則に読み替えて含む。
use super::*;
use std::process::Stdio;

const MINUTE_MS: &str = "1000";
const LONG_MINUTE_MS: &str = "10000";
/// 偽 Chrome の応答に入れてある文字列。MCP の応答・標準エラー・状態ファイルに出てはならない
const FAKES: [&str; 7] = [
    "fake-cookie",
    "fake x error text",
    "fake automation text",
    "fake limit text",
    "fake rate text",
    "fake upload automation text",
    "fake upload rate text",
];

/// 冷却の1分を1秒に縮めた指定
fn guard_opts() -> Opts {
    Opts {
        guard_minute_ms: Some(MINUTE_MS),
        ..Opts::default()
    }
}

/// 冷却の1分を10秒に縮めた指定（冷却が続く間に、いくつかの確認を済ませる）
fn long_guard_opts() -> Opts {
    Opts {
        guard_minute_ms: Some(LONG_MINUTE_MS),
        ..Opts::default()
    }
}

pub(crate) fn text_args(text: &str) -> Value {
    json!({"text": text})
}

fn japanese(count: usize) -> String {
    "あ".repeat(count)
}

pub(crate) fn no_fakes(text: &str) -> Result<()> {
    for fake in FAKES {
        ensure!(!text.contains(fake), "A fake provider text leaked: {fake}");
    }
    Ok(())
}

pub(crate) fn collect_files(dir: &Path, files: &mut Vec<PathBuf>) -> Result<()> {
    let Ok(entries) = std::fs::read_dir(dir) else {
        return Ok(());
    };
    for entry in entries {
        let path = entry?.path();
        // Unix の Chrome の使用中の印（`SingletonLock`）は、存在しないファイルを指すリンク。中身は読めない
        if std::fs::symlink_metadata(&path)?.file_type().is_symlink() {
            continue;
        }
        if path.is_dir() {
            collect_files(&path, files)?;
        } else {
            files.push(path);
        }
    }
    Ok(())
}

/// 状態ルートの全ファイルに、偽の提供元の文面や追加の禁止語が無いことを確かめる
pub(crate) fn scan_state(env: &Env, forbidden: &[&str]) -> Result<()> {
    let mut files = vec![];
    collect_files(&env.state, &mut files)?;
    for file in files {
        let text = String::from_utf8_lossy(&std::fs::read(&file)?).into_owned();
        no_fakes(&text)?;
        for word in forbidden {
            ensure!(
                !text.contains(word),
                "A state file contains {word:?}: {}",
                file.display()
            );
        }
    }
    Ok(())
}

/// 状態ルートに作られるのは `post-guard/` と `browser/` だけで、冷却の状態ファイルに秘密・本文・提供元の文面が無い。
/// 状態ファイル（`.json`）の中身を返す。
fn guard_files(env: &Env, forbidden: &[&str]) -> Result<Vec<String>> {
    for entry in std::fs::read_dir(&env.state)? {
        let name = entry?.file_name();
        ensure!(
            name == "post-guard" || name == "browser",
            "Unexpected entry in the state root: {name:?}"
        );
    }
    let mut files = vec![];
    collect_files(&env.state.join("post-guard"), &mut files)?;
    let mut states = vec![];
    for file in &files {
        let text = String::from_utf8_lossy(&std::fs::read(file)?).into_owned();
        no_fakes(&text)?;
        for word in forbidden {
            ensure!(
                !text.contains(word),
                "Guard file contains {word:?}: {}",
                file.display()
            );
        }
        if file.extension().is_some_and(|e| e == "json") {
            states.push(text);
        }
    }
    ensure!(!states.is_empty(), "No guard state file");
    Ok(states)
}

/// `retryAfter`（RFC3339 の UTC）と `retryAfterSeconds`（1以上）を確かめる
fn check_retry(e: &Value, max_seconds: u64) -> Result<()> {
    let seconds = e["retryAfterSeconds"].as_u64().unwrap_or(0);
    let at = e["retryAfter"].as_str().unwrap_or_default();
    ensure!(
        (1..=max_seconds).contains(&seconds)
            && at.ends_with('Z')
            && chrono::DateTime::parse_from_rfc3339(at).is_ok(),
        "Invalid retry information: {e}"
    );
    Ok(())
}

/// 冷却の応答を確かめ、`retryAfter` を返す
fn check_cooldown(e: &Value, reason: &str, max_seconds: u64) -> Result<String> {
    ensure!(
        e["code"] == "POST_COOLDOWN"
            && e["stage"] == "post_guard"
            && e["postAttempted"] == false
            && e["uploadAttempts"] == 0
            && e["cooldownReason"] == reason
            && e["nextStep"].is_string(),
        "Unexpected cooldown response ({reason}): {e}"
    );
    check_retry(e, max_seconds)?;
    // 解除のコマンドを示すのは、送信中以外の冷却の nextStep だけ。
    let shows_clear = e["nextStep"].as_str().is_some_and(|s| {
        s.contains("the path registered as the MCP command) with `--post-guard clear`")
            && !s.contains("plumivox --post-guard")
    });
    ensure!(
        shows_clear == (reason != "post_in_progress"),
        "Unexpected clear hint in nextStep ({reason}): {e}"
    );
    // 応答にはアカウントの設定名とユーザー名が付く。それ以外には、ユーザー名が出ない。
    ensure!(
        e["userName"] == "alice",
        "No user name in the response: {e}"
    );
    let mut rest = e.clone();
    rest.as_object_mut()
        .context("Not an object")?
        .remove("userName");
    let raw = rest.to_string();
    no_fakes(&raw)?;
    ensure!(!raw.contains("alice"), "User name in a cooldown response");
    Ok(e["retryAfter"].as_str().unwrap_or_default().to_owned())
}

/// `retryAfter` を過ぎるまで待つ
async fn wait_until(retry_after: &str) -> Result<()> {
    let at = chrono::DateTime::parse_from_rfc3339(retry_after)?.with_timezone(&chrono::Utc);
    let wait = (at - chrono::Utc::now()).to_std().unwrap_or_default();
    ensure!(
        wait < Duration::from_secs(30),
        "Cooldown is too long: {wait:?}"
    );
    tokio::time::sleep(wait + Duration::from_millis(150)).await;
    Ok(())
}

/// 呼び出しの前後で、偽 Chrome の記録が増えていない（Chrome を起動せず、CDP 要求もしていない）
fn unchanged(env: &Env, user: &str, before: usize) -> Result<()> {
    ensure!(
        env.trace(user).len() == before,
        "The cooldown touched the browser"
    );
    Ok(())
}

/// 偽 Chrome の記録が増えなくなるまで待って、その長さを返す（取り残された Chrome の後始末を待つ）
async fn settled_len(env: &Env, user: &str) -> usize {
    let mut last = env.trace(user).len();
    for _ in 0..50 {
        tokio::time::sleep(Duration::from_millis(400)).await;
        let now = env.trace(user).len();
        if now == last {
            break;
        }
        last = now;
    }
    last
}

pub(crate) async fn close(c: &mut McpClient) -> Result<()> {
    c.close().await?;
    no_fakes(&c.stderr())?;
    ensure!(
        !c.stderr().contains("alice"),
        "User name in the child diagnostics"
    );
    Ok(())
}

/// `plumivox --post-guard <args>` を、隔離した状態ルートで端末なしに実行する
async fn guard_cli(root: &Path, args: &[&str]) -> Result<(i32, String, String)> {
    let mut command = tokio::process::Command::new(env!("CARGO_BIN_EXE_plumivox"));
    #[cfg(windows)]
    command.creation_flags(0x0800_0000);
    let output = command
        .arg("--post-guard")
        .args(args)
        .env("PLUMIVOX_STATE_DIR", root)
        .env("PLUMIVOX_LANGUAGE", "en")
        .env_remove("PLUMIVOX_POST_GUARD_TEST")
        .stdin(Stdio::null())
        .kill_on_drop(true)
        .output()
        .await
        .context("Cannot run plumivox --post-guard")?;
    Ok((
        output.status.code().unwrap_or(-1),
        String::from_utf8_lossy(&output.stdout).into_owned(),
        String::from_utf8_lossy(&output.stderr).into_owned(),
    ))
}

/// フォルダーへのリンク（Windows はジャンクション）を作る
fn directory_link(link: &std::path::Path, target: &std::path::Path) -> Result<()> {
    #[cfg(windows)]
    {
        let status = std::process::Command::new("cmd")
            .args(["/c", "mklink", "/J"])
            .arg(link)
            .arg(target)
            .stdout(Stdio::null())
            .status()?;
        ensure!(status.success(), "mklink failed");
    }
    #[cfg(unix)]
    std::os::unix::fs::symlink(target, link)?;
    Ok(())
}

fn one_account(h: &Harness) -> Result<Env> {
    h.env(&[("main", "alice")], Some("main"))
}

pub fn run(h: &Arc<Harness>) {
    accounts_and_sessions(h);
    posting(h);
    image_upload(h);
    video_upload(h);
    post_button(h);
    image_files(h);
    selection(h);
    cancellation(h);
    guard_cases(h);
    rejection_log_cases(h);
    legacy_config_cases(h);
    login_cases(h);
}

/// `plumivox --rejection-log <args>` を、隔離した状態ルートで端末なしに実行する
async fn rejection_cli(root: &Path, args: &[&str]) -> Result<(i32, String, String)> {
    let mut command = tokio::process::Command::new(env!("CARGO_BIN_EXE_plumivox"));
    #[cfg(windows)]
    command.creation_flags(0x0800_0000);
    let output = command
        .arg("--rejection-log")
        .args(args)
        .env("PLUMIVOX_STATE_DIR", root)
        .env("PLUMIVOX_LANGUAGE", "en")
        .stdin(Stdio::null())
        .kill_on_drop(true)
        .output()
        .await
        .context("Cannot run plumivox --rejection-log")?;
    Ok((
        output.status.code().unwrap_or(-1),
        String::from_utf8_lossy(&output.stdout).into_owned(),
        String::from_utf8_lossy(&output.stderr).into_owned(),
    ))
}

/// `--rejection-log show` の出力（1行1件の JSON）を読む
fn rejection_records(out: &str) -> Result<Vec<Value>> {
    out.lines()
        .filter(|line| !line.trim().is_empty())
        .map(|line| Ok(serde_json::from_str(line)?))
        .collect()
}

/// 記録・応答・標準エラーに出てはならない語（本人のユーザー名・メール・電話・Cookie・投稿の本文）
const RECORD_FORBIDDEN: [&str; 8] = [
    "rejected body text",
    "bob_other",
    "t.co/abc123",
    "alice",
    "someone@example.test",
    "90-1234",
    "fake-cookie",
    "Cookie",
];

fn ensure_no_words(what: &str, text: &str, words: &[&str]) -> Result<()> {
    for word in words {
        ensure!(!text.contains(word), "{what} contains {word:?}");
    }
    Ok(())
}

/// 拒否記録の保存先（状態ルートの下）
fn rejection_log_file(env: &Env) -> PathBuf {
    env.state
        .join("diagnostics")
        .join("provider-rejections.jsonl")
}

fn rejection_log_cases(h: &Arc<Harness>) {
    case!(
        h,
        "An enabled rejection log saves redacted X messages for post and upload refusals",
        {
            let env = one_account(h)?;
            let (code, out, err) = rejection_cli(&env.state, &["on"]).await?;
            ensure!(code == 0, "on failed: {code}: {err}");
            ensure!(
                out.contains("ON for 7 day(s)") && out.contains("X rejects"),
                "Unexpected on message: {out}"
            );
            let mut c = env.spawn(&Opts::default()).await?;
            // (場面, 段階, 要求, HTTP 状態, X のコード, 伏字後の文面, 画像を付けるか)
            let cases = [
                (
                    "post-226",
                    "post_creation",
                    "CreateTweet",
                    200,
                    226,
                    // 本文・他人の @名前・URL も伏せる
                    "fake automation text for <secret> at <email> or <phone>: <post_text> by <user> see <url>",
                    false,
                ),
                (
                    "post-344",
                    "post_creation",
                    "CreateTweet",
                    200,
                    344,
                    "fake limit text for <secret> at <email> or <phone>",
                    false,
                ),
                (
                    "post-429",
                    "post_creation",
                    "CreateTweet",
                    429,
                    88,
                    "fake rate text for <secret> at <email> or <phone>",
                    false,
                ),
                (
                    "upload-226",
                    "image_upload",
                    "upload.x.com",
                    403,
                    226,
                    "fake upload automation text for <secret> at <email> or <phone>",
                    true,
                ),
            ];
            for (index, (scene, stage, endpoint, status, x_code, text, image)) in
                cases.into_iter().enumerate()
            {
                env.scene("alice", scene)?;
                let args = if image {
                    json!({"text":"rejected body text","images":[path_str(&env.png)]})
                } else {
                    text_args("rejected body text")
                };
                let e = call_err(&c, "post_tweet", args).await?;
                ensure!(
                    e["stage"] == stage && e["rejectionTextRecorded"] == true,
                    "Unexpected response for {scene}: {e}"
                );
                // 応答には X の文面を返さない。
                no_fakes(&e.to_string())?;
                let (code, out, err) = rejection_cli(&env.state, &["show"]).await?;
                ensure!(code == 0, "show failed: {code}: {err}");
                let records = rejection_records(&out)?;
                ensure!(
                    records.len() == index + 1,
                    "Expected {} record(s) after {scene}: {out}",
                    index + 1
                );
                let record = &records[index];
                ensure!(
                    record["schema"] == 2
                        && record["tool"] == "post_tweet"
                        && record["account"] == "main"
                        && record["stage"] == stage
                        && record["endpoint"] == endpoint
                        && record["httpStatus"] == status
                        && record["postAttempted"] == !image
                        && record["imageCount"] == usize::from(image)
                        && record["xCodes"] == json!([x_code])
                        && record["texts"][0]["text"] == text
                        && record["texts"][0]["truncated"] == false
                        && record["rejectionReasonSource"] == "x_code",
                    "Unexpected record for {scene}: {record}"
                );
                ensure_no_words(&format!("record for {scene}"), &out, &RECORD_FORBIDDEN)?;
            }
            close(&mut c).await?;
            // 保存したファイルそのものにも、本文・ユーザー名・メール・電話・Cookie・要求ヘッダーが無い。
            let file = std::fs::read_to_string(rejection_log_file(&env))?;
            ensure_no_words("the rejection log file", &file, &RECORD_FORBIDDEN)?;
            // 状態ルートのほかのファイルには、X の文面そのものも無い。
            let log = rejection_log_file(&env);
            let mut files = vec![];
            collect_files(&env.state, &mut files)?;
            for path in files.iter().filter(|path| **path != log) {
                let text = String::from_utf8_lossy(&std::fs::read(path)?).into_owned();
                no_fakes(&text)?;
            }
            // 閲覧・件数・削除。
            let (code, out, _) = rejection_cli(&env.state, &["status"]).await?;
            ensure!(
                code == 0 && out.contains("ON until") && out.contains("Saved records: 4"),
                "Unexpected status: {out}"
            );
            let (code, _, _) = rejection_cli(&env.state, &["clear"]).await?;
            ensure!(code == 0, "clear failed: {code}");
            let (_, out, _) = rejection_cli(&env.state, &["show"]).await?;
            ensure!(out.trim().is_empty(), "Records remain after clear: {out}");
        }
    );
    case!(h, "A disabled or stopped rejection log records nothing", {
        let env = one_account(h)?;
        let mut c = env.spawn(&Opts::default()).await?;
        env.scene("alice", "post-226")?;
        let e = call_err(&c, "post_tweet", text_args("rejected body text")).await?;
        ensure!(
            e["xRejected"] == true && e["rejectionTextRecorded"].is_null(),
            "A record was reported while the log is off: {e}"
        );
        ensure!(
            !env.state.join("diagnostics").exists(),
            "A diagnostics folder was created while the log is off"
        );
        let (code, out, _) = rejection_cli(&env.state, &["status"]).await?;
        ensure!(
            code == 0 && out.contains("OFF") && out.contains("Saved records: 0"),
            "Unexpected status: {out}"
        );
        // 有効にしてすぐ止めると、その後の拒否は記録されない（止めても既存の記録は残る）。
        let (code, _, _) = rejection_cli(&env.state, &["on"]).await?;
        ensure!(code == 0);
        let (code, _, _) = rejection_cli(&env.state, &["off"]).await?;
        ensure!(code == 0);
        let e = call_err(&c, "post_tweet", text_args("rejected body text")).await?;
        ensure!(
            e["rejectionTextRecorded"].is_null(),
            "A record was reported after the log was stopped: {e}"
        );
        let (_, out, _) = rejection_cli(&env.state, &["show"]).await?;
        ensure!(out.trim().is_empty(), "A record was saved after off: {out}");
        close(&mut c).await?;
    });
    case!(
        h,
        "A rejection log setting that is expired, inverted or over the 30 day limit records nothing",
        {
            let env = one_account(h)?;
            let mut c = env.spawn(&Opts::default()).await?;
            let now = std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)?
                .as_secs();
            let dir = env.state.join("diagnostics");
            // (有効にした時刻, 期限): 期限切れ・30日超・期限が開始より前
            for (at, until) in [
                (now - 200, now - 100),
                (now, now + 31 * 86_400),
                (now + 100, now + 50),
            ] {
                std::fs::create_dir_all(&dir)?;
                std::fs::write(
                    dir.join("rejection-log.json"),
                    serde_json::to_vec(&json!({"enabled_until": until, "enabled_at": at}))?,
                )?;
                env.scene("alice", "post-226")?;
                let e = call_err(&c, "post_tweet", text_args("rejected body text")).await?;
                ensure!(
                    e["xRejected"] == true && e["rejectionTextRecorded"].is_null(),
                    "A record was reported for {at} {until}: {e}"
                );
                ensure!(
                    !rejection_log_file(&env).exists(),
                    "The log was written for {at} {until}"
                );
                // 設定ファイルのほかには何も作られず（`show` が作る排他の印だけは除く）、`show` の記録も増えない。
                let names: Vec<std::ffi::OsString> = std::fs::read_dir(&dir)?
                    .map(|entry| Ok(entry?.file_name()))
                    .collect::<Result<Vec<_>>>()?
                    .into_iter()
                    .filter(|name| name != "provider-rejections.lock")
                    .collect();
                ensure!(
                    names == [std::ffi::OsString::from("rejection-log.json")],
                    "Unexpected diagnostics entries for {at} {until}: {names:?}"
                );
                let (_, out, _) = rejection_cli(&env.state, &["show"]).await?;
                ensure!(out.trim().is_empty(), "A record was shown: {out}");
            }
            close(&mut c).await?;
        }
    );
}

/// 旧設定の秘密値。読まれず、応答・状態ファイル・標準エラーに出ない
const LEGACY_SECRETS: [&str; 6] = [
    "legacy-api-key-never-display",
    "legacy-password-never-display",
    "legacy-totp-never-display",
    "legacy-cookie-never-display",
    "legacy-mail-never-display@example.test",
    "legacy-proxy-pass-never-display",
];

fn legacy_config_cases(h: &Arc<Harness>) {
    case!(
        h,
        "An old twitterapi_io section keeps only the user name and the default account",
        {
            let env = one_account(h)?;
            // 旧設定（x_accounts が無く、twitterapi_io 節だけ。API キー・パスワード・TOTP・Cookie を含む）。
            let legacy = json!({"twitterapi_io":{
                "default_account":"main",
                "api_key":LEGACY_SECRETS[0],
                "main":{"user_name":"alice","api_key":LEGACY_SECRETS[0],
                    "password":LEGACY_SECRETS[1],"totp_secret":LEGACY_SECRETS[2],
                    "login_cookies":LEGACY_SECRETS[3],"email":LEGACY_SECRETS[4],
                    "proxy":format!("http://user:{}@127.0.0.1:1", LEGACY_SECRETS[5])},
                "other":{"user_name":"bob_other","api_key":LEGACY_SECRETS[0]}}});
            std::fs::write(&env.secrets, serde_json::to_vec(&legacy)?)?;
            env.scene("alice", "post-ok")?;
            let mut c = env.spawn(&Opts::default()).await?;
            let list = call_ok(&c, "list_accounts", json!({})).await?;
            let accounts = list["accounts"].as_array().cloned().unwrap_or_default();
            let main = accounts.iter().find(|a| a["account"] == "main");
            let other = accounts.iter().find(|a| a["account"] == "other");
            ensure!(
                main.is_some_and(|a| a["userName"] == "alice" && a["isDefault"] == true)
                    && other.is_some_and(|a| a["userName"] == "bob_other"),
                "The user names and the default were not carried over: {list}"
            );
            let posted = call_ok(&c, "post_tweet", text_args("legacy config post")).await?;
            ensure!(
                posted["account"] == "main" && posted["tweetId"].is_string(),
                "Unexpected post: {posted}"
            );
            let mut shown = list.to_string();
            shown.push_str(&posted.to_string());
            close(&mut c).await?;
            shown.push_str(&c.stderr());
            let mut files = vec![];
            collect_files(&env.state, &mut files)?;
            for path in &files {
                shown.push_str(&String::from_utf8_lossy(&std::fs::read(path)?));
            }
            ensure_no_words("a response, state file or stderr", &shown, &LEGACY_SECRETS)?;
            // 旧設定のファイルは書き換えない。
            ensure!(std::fs::read(&env.secrets)? == serde_json::to_vec(&legacy)?);
        }
    );
}

fn accounts_and_sessions(h: &Arc<Harness>) {
    case!(h, "list_accounts reports the browser profile", {
        let env = h.env(&[("main", "alice"), ("bad", "bad name!")], Some("main"))?;
        let mut c = env.spawn(&Opts::default()).await?;
        let list = call_ok(&c, "list_accounts", json!({})).await?;
        let find = |list: &Value, name: &str| -> Value {
            list["accounts"]
                .as_array()
                .and_then(|a| a.iter().find(|x| x["account"] == name))
                .cloned()
                .unwrap_or(Value::Null)
        };
        let main = find(&list, "main");
        ensure!(
            main["userName"] == "alice"
                && main["isDefault"] == true
                && main["browserProfile"] == "missing"
                && main["postConfigured"] == false,
            "Unexpected entry before any browser call: {main}"
        );
        let bad = find(&list, "bad");
        ensure!(
            bad["userName"].is_null()
                && bad["browserProfile"] == "missing"
                && bad["postConfigured"] == false,
            "Unexpected entry for an invalid user name: {bad}"
        );
        env.scene("alice", "post-ok")?;
        call_ok(&c, "post_tweet", text_args("list accounts post")).await?;
        let list = call_ok(&c, "list_accounts", json!({})).await?;
        let main = find(&list, "main");
        ensure!(
            main["browserProfile"] == "present" && main["postConfigured"] == true,
            "Unexpected entry after a post: {main}"
        );
        close(&mut c).await?;
    });
    case!(
        h,
        "check_session reports the signed-in state without acting",
        {
            let env = h.env(
                &[("one", "alice"), ("two", "bobby"), ("three", "carol")],
                Some("one"),
            )?;
            env.scene("alice", "")?;
            env.scene("bobby", "login-wall")?;
            env.scene("carol", "account-mismatch")?;
            let mut c = env.spawn(&Opts::default()).await?;
            let ok = call_ok(&c, "check_session", json!({"account":"one"})).await?;
            ensure!(
                ok["account"] == "one" && ok["signedIn"] == true && ok["userMatches"] == true,
                "Unexpected signed-in result: {ok}"
            );
            ensure!(ok["nextStep"].is_null(), "Unexpected nextStep: {ok}");
            let out = call_ok(&c, "check_session", json!({"account":"two"})).await?;
            ensure!(
                out["signedIn"] == false
                    && out["userMatches"] == false
                    && out["nextStep"].is_string(),
                "Unexpected signed-out result: {out}"
            );
            let other = call_ok(&c, "check_session", json!({"account":"three"})).await?;
            ensure!(
                other["signedIn"] == true
                    && other["userMatches"] == false
                    && other["nextStep"].is_string(),
                "Unexpected mismatch result: {other}"
            );
            for user in ["alice", "bobby", "carol"] {
                let trace = env.trace(user);
                ensure!(launches(&trace) == 1, "Unexpected launches for {user}");
                ensure!(
                    post_clicks(&trace) == 0
                        && !has_method(&trace, "Input.insertText")
                        && !has_method(&trace, "DOM.setFileInputFiles"),
                    "check_session acted on the page for {user}"
                );
                ensure!(has_method(&trace, "Page.navigate"));
            }
            close(&mut c).await?;
        }
    );
}

/// 投稿の結果の分類・プロファイルなし（画像と投稿ボタンは続く関数）
fn posting(h: &Arc<Harness>) {
    case!(
        h,
        "post_tweet posts once with the weighted length and leaks nothing",
        {
            let env = one_account(h)?;
            env.scene("alice", "post-ok")?;
            let mut c = env.spawn(&Opts::default()).await?;
            let v = call_ok(&c, "post_tweet", text_args(&japanese(140))).await?;
            ensure!(
                v["account"] == "main"
                    && v["tweetId"].is_string()
                    && v["url"].is_string()
                    && v["weightedLength"] == 280
                    && v["confirmedBy"].is_string(),
                "Unexpected success value: {v}"
            );
            no_fakes(&v.to_string())?;
            ensure!(
                !v.to_string().contains(&path_str(&env.state)),
                "A path leaked in the result"
            );
            let trace = env.trace("alice");
            ensure!(post_clicks(&trace) == 1, "Expected exactly one click");
            ensure!(launches(&trace) == 1);
            close(&mut c).await?;
            scan_state(&env, &["Cookie", "cookie="])?;
        }
    );
    case!(
        h,
        "Invalid text and images are refused without starting Chrome",
        {
            let env = one_account(h)?;
            let mut c = env.spawn(&Opts::default()).await?;
            let e = call_err(&c, "post_tweet", text_args(&japanese(141))).await?;
            ensure!(
                e["code"] == "INVALID_TEXT" && e["stage"] == "input_validation",
                "Unexpected error: {e}"
            );
            let missing = path_str(&env.dir.join("missing.png"));
            let e = call_err(
                &c,
                "post_tweet",
                json!({"text":"image check","images":[missing]}),
            )
            .await?;
            ensure!(
                e["code"] == "INVALID_IMAGE" && e["stage"] == "input_validation",
                "Unexpected error: {e}"
            );
            let movie = video_file(&env)?;
            for args in [
                json!({"text":"video check","video":path_str(&env.dir.join("missing.mp4"))}),
                json!({"text":"video check","video":path_str(&env.png)}),
                json!({"text":"video check","video":movie,"images":[path_str(&env.png)]}),
            ] {
                let e = call_err(&c, "post_tweet", args).await?;
                ensure!(
                    e["code"] == "INVALID_VIDEO" && e["postAttempted"] == false,
                    "Unexpected error: {e}"
                );
            }
            // 画像の中身・大きさ・形式の判定は `x::compose` の単体テストで確かめる（ここは MCP の経路と Chrome 不起動だけ）
            let five = vec![path_str(&env.png); 5];
            // 5枚以上は、入力の定義（maxItems）の段階で JSON-RPC の不正な引数として断られる。
            let refused = c
                .call_tool("post_tweet", json!({"text":"image check","images":five}))
                .await;
            ensure!(
                refused
                    .as_ref()
                    .is_err_and(|e| e.to_string().contains("-32602"))
                    || refused.as_ref().is_ok_and(|v| v["isError"] == true),
                "Five images were not refused: {refused:?}"
            );
            ensure!(
                env.trace("alice").is_empty(),
                "Chrome was started for invalid input"
            );
            ensure!(
                !env.state.join("post-guard").exists(),
                "A cooldown record was made for invalid input"
            );
            close(&mut c).await?;
        }
    );
    case!(
        h,
        "Results without a confirmed post ID are POST_UNCERTAIN and do not cool down",
        {
            for scene in [
                "post-no-id",
                "post-noresponse",
                "post-5xx",
                "post-norequest",
            ] {
                let env = one_account(h)?;
                env.scene("alice", scene)?;
                let opts = Opts {
                    guard_minute_ms: Some(LONG_MINUTE_MS),
                    ..Opts::default()
                };
                let mut c = env.spawn(&opts).await?;
                let e = call_err(&c, "post_tweet", text_args("uncertain post")).await?;
                ensure!(
                    e["code"] == "POST_UNCERTAIN"
                        && e["postAttempted"] == true
                        && e["nextStep"].is_string(),
                    "Unexpected result for {scene}: {e}"
                );
                no_fakes(&e.to_string())?;
                let trace = env.trace("alice");
                ensure!(post_clicks(&trace) == 1, "Expected one click for {scene}");
                // 成否不明には冷却を付けない。呼び直すと（新しい呼び出しとして）そのまま送れる。
                env.scene("alice", "post-ok")?;
                call_ok(&c, "post_tweet", text_args("uncertain again")).await?;
                ensure!(
                    post_clicks(&env.trace("alice")) == 2,
                    "No second click for {scene}"
                );
                close(&mut c).await?;
            }
        }
    );
    case!(
        h,
        "A post created by another account is ACCOUNT_MISMATCH with the ID, and does not cool down",
        {
            let env = one_account(h)?;
            env.scene("alice", "post-other-author")?;
            let opts = Opts {
                guard_minute_ms: Some(LONG_MINUTE_MS),
                ..Opts::default()
            };
            let mut c = env.spawn(&opts).await?;
            let e = call_err(&c, "post_tweet", text_args("wrong author")).await?;
            ensure!(
                e["code"] == "ACCOUNT_MISMATCH"
                    && e["postAttempted"] == true
                    && e["tweetId"] == "1234567890"
                    && e["nextStep"].is_string(),
                "Unexpected result: {e}"
            );
            // 投稿済みの案内は、呼び直しを促す文に置き換わらない
            ensure!(
                e["nextStep"].as_str().is_some_and(|s| {
                    s.contains("Do not call post_tweet again")
                        && !s.contains("call this tool again")
                }),
                "The next step was replaced: {e}"
            );
            no_fakes(&e.to_string())?;
            ensure!(post_clicks(&env.trace("alice")) == 1, "Expected one click");
            env.scene("alice", "post-ok")?;
            call_ok(&c, "post_tweet", text_args("wrong author again")).await?;
            ensure!(post_clicks(&env.trace("alice")) == 2, "No second click");
            close(&mut c).await?;
        }
    );
    case!(
        h,
        "Failures before the click report postAttempted false and do not cool down",
        {
            for (scene, code) in [
                ("login-wall", Some("SESSION_REQUIRED")),
                ("account-mismatch", Some("ACCOUNT_MISMATCH")),
                ("boost-sheet", None),
            ] {
                let env = one_account(h)?;
                env.scene("alice", scene)?;
                // 冷却を有効にして、失敗の直後の投稿が冷却にならず成功することを確かめる
                let mut c = env
                    .spawn(&Opts {
                        guard_minute_ms: Some(MINUTE_MS),
                        ..Opts::default()
                    })
                    .await?;
                let e = call_err(&c, "post_tweet", text_args("blocked post")).await?;
                ensure!(
                    e["postAttempted"] == false && e["stage"] == "browser_prepare",
                    "Unexpected result for {scene}: {e}"
                );
                if let Some(code) = code {
                    ensure!(e["code"] == code, "Unexpected code for {scene}: {e}");
                }
                ensure!(post_clicks(&env.trace("alice")) == 0, "Clicked for {scene}");
                // 想定外の画面で止まるとタブが残る。偽 Chrome は場面を起動時に1回だけ読むので、閉じてから次へ進む。
                if let Some(session) = e["browserSession"].as_str() {
                    let closed = json!({"browserSession": session, "action": "close"});
                    call_ok(&c, "browser_action", closed).await?;
                    eventually("the kept tab to be closed", || {
                        has_method(&env.trace("alice"), "Browser.close")
                    })
                    .await?;
                }
                env.scene("alice", "post-ok")?;
                let v = call_ok(&c, "post_tweet", text_args("recovered post")).await?;
                ensure!(v["tweetId"].is_string(), "No post after {scene}: {v}");
                close(&mut c).await?;
            }
        }
    );
    case!(
        h,
        "A post that cannot be ready within its time limit stops without a click",
        {
            let env = one_account(h)?;
            env.scene("alice", "slow-home=5000")?;
            let mut c = env
                .spawn(&Opts {
                    guard_minute_ms: Some(MINUTE_MS),
                    click_limit_ms: Some("2000"),
                    ..Opts::default()
                })
                .await?;
            let e = call_err(&c, "post_tweet", text_args("out of time")).await?;
            ensure!(
                e["code"] == "BROWSER_TIMEOUT"
                    && e["postAttempted"] == false
                    && e["message"]
                        .as_str()
                        .is_some_and(|m| m.contains("nothing was posted")),
                "Unexpected result: {e}"
            );
            ensure!(post_clicks(&env.trace("alice")) == 0, "Clicked");
            close(&mut c).await?;

            // 画像を送った後の期限切れは、画像の段階の失敗のまま（stage・uploadAttempts を保つ）
            let env = one_account(h)?;
            env.scene("alice", "upload-stall")?;
            let mut c = env
                .spawn(&Opts {
                    guard_minute_ms: Some(MINUTE_MS),
                    click_limit_ms: Some("8000"),
                    ..Opts::default()
                })
                .await?;
            let args = json!({"text": "stalled image", "images": [env.png]});
            let e = call_err(&c, "post_tweet", args).await?;
            ensure!(
                e["code"] == "IMAGE_UPLOAD_FAILED"
                    && e["stage"] == "image_upload"
                    && e["uploadAttempts"] == 1
                    && e["postAttempted"] == false
                    && e["message"]
                        .as_str()
                        .is_some_and(|m| m.contains("time limit")),
                "Unexpected result: {e}"
            );
            ensure!(post_clicks(&env.trace("alice")) == 0, "Clicked");
            close(&mut c).await?;
        }
    );
    case!(
        h,
        "A human check stops the post and the reads at once with the sign-in next step",
        {
            let env = one_account(h)?;
            env.scene("alice", "human-check")?;
            let mut c = env
                .spawn(&Opts {
                    guard_minute_ms: Some(MINUTE_MS),
                    ..Opts::default()
                })
                .await?;
            for (tool, args) in [
                ("check_session", json!({})),
                ("get_my_posts", json!({})),
                ("post_tweet", text_args("human check")),
            ] {
                let e = call_err(&c, tool, args).await?;
                ensure!(
                    e["code"] == "HUMAN_CHECK_REQUIRED"
                        && e["browserSession"].is_null()
                        && e["nextStep"]
                            .as_str()
                            .is_some_and(|s| s.contains("login_account") && s.contains("\"main\"")),
                    "Unexpected result for {tool}: {e}"
                );
            }
            ensure!(post_clicks(&env.trace("alice")) == 0, "Clicked");
            close(&mut c).await?;
        }
    );
    case!(
        h,
        "A composer that disappears after the click reports its step and page area and is not recorded",
        {
            for (scene, code, area, kept) in [
                ("composer-vanish", "BROWSER_UNEXPECTED_SCREEN", "home", true),
                (
                    "composer-to-compose",
                    "BROWSER_UNEXPECTED_SCREEN",
                    "compose",
                    false,
                ),
                (
                    "composer-to-account",
                    "HUMAN_CHECK_REQUIRED",
                    "humanCheck",
                    false,
                ),
            ] {
                let env = one_account(h)?;
                env.scene("alice", scene)?;
                let mut c = env
                    .spawn(&Opts {
                        guard_minute_ms: Some(MINUTE_MS),
                        ..Opts::default()
                    })
                    .await?;
                let e = call_err(&c, "post_tweet", text_args("vanishing composer")).await?;
                ensure!(
                    e["code"] == code
                        && e["stage"] == "browser_prepare"
                        && e["postAttempted"] == false
                        && e["composerStep"] == "afterClick"
                        && e["pageArea"] == area
                        && e["browserSession"].is_string() == kept,
                    "Unexpected result for {scene}: {e}"
                );
                let fragment = if code == "HUMAN_CHECK_REQUIRED" {
                    "human check"
                } else {
                    "disappeared after it was clicked"
                };
                ensure!(
                    e["message"].as_str().is_some_and(|m| m.contains(fragment)),
                    "Unexpected message for {scene}: {e}"
                );
                // 人間チェックの nextStep は、サーバーが設定名入りの文にする
                ensure!(
                    code != "HUMAN_CHECK_REQUIRED"
                        || e["nextStep"]
                            .as_str()
                            .is_some_and(|s| s.contains("login_account") && s.contains("\"main\"")),
                    "No account in nextStep for {scene}: {e}"
                );
                ensure!(post_clicks(&env.trace("alice")) == 0, "Clicked for {scene}");
                if let Some(session) = e["browserSession"].as_str() {
                    let closed = json!({"browserSession": session, "action": "close"});
                    call_ok(&c, "browser_action", closed).await?;
                    eventually("the kept tab to be closed", || {
                        has_method(&env.trace("alice"), "Browser.close")
                    })
                    .await?;
                }
                // 記録されない（冷却が付かない）ので、次の投稿は送れる
                env.scene("alice", "post-ok")?;
                let v = call_ok(&c, "post_tweet", text_args("recovered post")).await?;
                ensure!(v["tweetId"].is_string(), "No post after {scene}: {v}");
                close(&mut c).await?;
            }
        }
    );
    case!(
        h,
        "An X refusal at the image stage starts a cooldown and the next post is not sent",
        {
            for (scene, reason) in [
                ("upload-429", "rate_limit"),
                ("upload-226", "automation_suspected"),
            ] {
                let env = one_account(h)?;
                env.scene("alice", scene)?;
                let mut c = env.spawn(&long_guard_opts()).await?;
                let args = json!({"text":"image refusal","images":[path_str(&env.png)]});
                let e = call_err(&c, "post_tweet", args.clone()).await?;
                ensure!(
                    e["code"] == "IMAGE_UPLOAD_FAILED"
                        && e["stage"] == "image_upload"
                        && e["postAttempted"] == false
                        && e["xRejected"] == true
                        && e["rejectionReasons"] == json!([reason])
                        && e["cooldownReason"] == reason,
                    "Unexpected image refusal for {scene}: {e}"
                );
                no_fakes(&e.to_string())?;
                check_retry(&e, 1800)?;
                let trace = env.trace("alice");
                ensure!(post_clicks(&trace) == 0, "Clicked after {scene}");
                ensure!(
                    trace
                        .iter()
                        .filter(|x| x["method"] == "DOM.setFileInputFiles")
                        .count()
                        == 1,
                    "The upload was retried for {scene}"
                );
                // 冷却中は、Chrome を起動せず CDP 要求も出さない。
                env.scene("alice", "post-ok")?;
                let before = settled_len(&env, "alice").await;
                let e = call_err(&c, "post_tweet", args).await?;
                check_cooldown(&e, reason, 1800)?;
                unchanged(&env, "alice", before)?;
                close(&mut c).await?;
                guard_files(&env, &["image refusal", "alice"])?;
            }
        }
    );
    case!(
        h,
        "Without a browser profile nothing starts and no profile is created",
        {
            let env = one_account(h)?;
            let mut c = env.spawn(&long_guard_opts()).await?;
            let v = call_ok(&c, "check_session", json!({})).await?;
            ensure!(
                v["account"] == "main"
                    && v["signedIn"] == false
                    && v["userMatches"] == false
                    && v["nextStep"].is_string(),
                "Unexpected check_session result: {v}"
            );
            let e = call_err(&c, "post_tweet", text_args("no profile")).await?;
            ensure!(
                e["code"] == "SESSION_REQUIRED"
                    && e["stage"] == "browser_prepare"
                    && e["postAttempted"] == false
                    && e["uploadAttempts"] == 0
                    && e["nextStep"].is_string(),
                "Unexpected error: {e}"
            );
            ensure!(env.trace("alice").is_empty(), "Chrome was started");
            ensure!(
                !env.state.join("post-guard").exists(),
                "A cooldown record was made"
            );
            let list = call_ok(&c, "list_accounts", json!({})).await?;
            ensure!(
                list["accounts"][0]["browserProfile"] == "missing"
                    && list["accounts"][0]["postConfigured"] == false,
                "A profile was created: {list}"
            );
            ensure!(
                !env.state.join("browser").exists()
                    || std::fs::read_dir(env.state.join("browser"))?
                        .next()
                        .is_none(),
                "A profile folder exists"
            );
            close(&mut c).await?;
        }
    );
}

/// 映像トラックを持つ 1 秒の最小の MP4 を作り、パスを返す
fn video_file(env: &Env) -> Result<String> {
    fn boxed(kind: &[u8; 4], body: &[u8]) -> Vec<u8> {
        let mut out = (body.len() as u32 + 8).to_be_bytes().to_vec();
        out.extend_from_slice(kind);
        out.extend_from_slice(body);
        out
    }
    let mut mvhd = vec![0u8; 12];
    mvhd.extend_from_slice(&1000u32.to_be_bytes());
    mvhd.extend_from_slice(&1000u32.to_be_bytes());
    let mut hdlr = vec![0u8; 8];
    hdlr.extend_from_slice(b"vide");
    let trak = boxed(b"trak", &boxed(b"mdia", &boxed(b"hdlr", &hdlr)));
    let moov = boxed(b"moov", &[boxed(b"mvhd", &mvhd), trak].concat());
    let path = env.dir.join("clip.mp4");
    std::fs::write(&path, [boxed(b"ftyp", b"isom"), moov].concat())?;
    Ok(path_str(&path))
}

/// 動画の添付と、X の処理の完了の判定
fn video_upload(h: &Arc<Harness>) {
    case!(
        h,
        "A video is attached once, waits for processing and is posted once",
        {
            let env = one_account(h)?;
            env.scene("alice", "post-ok")?;
            let video = video_file(&env)?;
            let expected = hex::encode(<sha2::Sha256 as sha2::Digest>::digest(std::fs::read(
                &video,
            )?));
            let mut c = env.spawn(&Opts::default()).await?;
            let v = call_ok(&c, "post_tweet", json!({"text":"video post","video":video})).await?;
            ensure!(v["tweetId"].is_string(), "No post ID: {v}");
            let trace = env.trace("alice");
            ensure!(post_clicks(&trace) == 1, "Unexpected click count");
            ensure!(
                trace
                    .iter()
                    .any(|x| x["event"] == "files" && x["hashes"] == json!([expected])),
                "The selected video differs"
            );
            let staged = std::fs::read_dir(env.profile("alice")?.join("uploads"))
                .map(|d| d.count())
                .unwrap_or(0);
            ensure!(staged == 0, "A staged video was left behind");
            close(&mut c).await?;
        }
    );
    case!(
        h,
        "A video that X cannot process or does not finish in time is not posted",
        {
            for (scene, reason) in [
                ("video-processing-failed", "processingFailed"),
                ("video-processing-stall", "timeout"),
            ] {
                let env = one_account(h)?;
                env.scene("alice", scene)?;
                let video = video_file(&env)?;
                let mut c = env
                    .spawn(&Opts {
                        upload_wait_ms: Some("3000"),
                        ..Opts::default()
                    })
                    .await?;
                let e = call_err(
                    &c,
                    "post_tweet",
                    json!({"text":"video failure","video":video}),
                )
                .await?;
                ensure!(
                    e["code"] == "VIDEO_UPLOAD_FAILED"
                        && e["stage"] == "video_upload"
                        && e["postAttempted"] == false
                        && e["uploadAttempts"] == 1
                        && e["uploadWait"]["reason"] == reason
                        && e["uploadWait"]["finalizedUploads"] == 1
                        && e["uploadWait"]["processingSucceeded"] == false,
                    "Unexpected result for {scene}: {e}"
                );
                let trace = env.trace("alice");
                ensure!(post_clicks(&trace) == 0, "Clicked: {scene}");
                ensure!(
                    trace
                        .iter()
                        .filter(|x| x["method"] == "DOM.setFileInputFiles")
                        .count()
                        == 1,
                    "The upload was retried"
                );
                close(&mut c).await?;
            }
        }
    );
}

/// 画像の添付とアップロードの完了の判定
fn image_upload(h: &Arc<Harness>) {
    case!(
        h,
        "Images are counted from the attachments tiles and the INIT, APPEND, FINALIZE upload order",
        {
            // 本物の X: 添付の入れ物（attachments）の中に画像ごとの group 枠があり（removeMedia の testid は無い）、
            // 要求は INIT（202）→ APPEND（204）→ FINALIZE（201）の順に終わる
            let env = one_account(h)?;
            // `attachments-outside`: 投稿欄の外（タイムラインの投稿など）にも入れ物と枠がある。数えない
            env.scene("alice", "post-ok,attachments-outside")?;
            let second = env.dir.join("second.png");
            let mut bytes = vec![137u8, 80, 78, 71, 13, 10, 26, 10];
            bytes.extend_from_slice(b"second-image");
            std::fs::write(&second, &bytes)?;
            let mut c = env.spawn(&Opts::default()).await?;
            let v = call_ok(
                &c,
                "post_tweet",
                json!({"text":"two images","images":[path_str(&env.png), path_str(&second)]}),
            )
            .await?;
            ensure!(v["tweetId"].is_string(), "No post ID: {v}");
            let trace = env.trace("alice");
            ensure!(post_clicks(&trace) == 1, "Unexpected click count");
            close(&mut c).await?;
        }
    );
    case!(
        h,
        "On the screen without test IDs a multi-line post is sent once and never presses Enter",
        {
            let env = one_account(h)?;
            env.scene("alice", "post-ok,untagged-ui")?;
            let mut c = env.spawn(&Opts::default()).await?;
            let v = call_ok(&c, "post_tweet", json!({"text": "one\n\ntwo"})).await?;
            ensure!(v["tweetId"].is_string(), "No post ID: {v}");
            let trace = env.trace("alice");
            ensure!(post_clicks(&trace) == 1, "Unexpected click count");
            ensure!(
                !trace
                    .iter()
                    .any(|e| e["method"] == "Input.dispatchKeyEvent"
                        && e["params"]["key"] == "Enter"),
                "Enter was pressed in the text area"
            );
            close(&mut c).await?;
        }
    );
    case!(
        h,
        "On the screen without test IDs a long post is confirmed by its own operation",
        {
            let env = one_account(h)?;
            env.scene("alice", "post-ok,untagged-ui,post-note")?;
            let mut c = env.spawn(&Opts::default()).await?;
            let v = call_ok(&c, "post_tweet", json!({"text": "long post"})).await?;
            ensure!(v["tweetId"] == "1234567890", "No post ID: {v}");
            ensure!(post_clicks(&env.trace("alice")) == 1);
            close(&mut c).await?;
        }
    );
    case!(
        h,
        "The screen without test IDs stops before the click on images, stray previews and a second post button",
        {
            let env = one_account(h)?;
            let image = json!({"text": "with image", "images": [path_str(&env.png)]});
            let text = json!({"text": "text only"});
            for (scene, args) in [
                ("post-ok,untagged-ui", image),
                ("post-ok,untagged-ui,untagged-preview", text.clone()),
                ("post-ok,untagged-ui,two-post-buttons", text),
            ] {
                // 場面は偽Chromeの起動時に決まるので、場面ごとに起動し直す
                env.scene("alice", scene)?;
                let mut c = env.spawn(&Opts::default()).await?;
                let e = call_err(&c, "post_tweet", args)
                    .await
                    .with_context(|| format!("scene {scene}"))?;
                ensure!(
                    e["code"] == "BROWSER_UNEXPECTED_SCREEN" && e["postAttempted"] == false,
                    "Unexpected result for {scene}: {e}"
                );
                let trace = env.trace("alice");
                ensure!(post_clicks(&trace) == 0, "A post was clicked: {scene}");
                // 画像の再試行を禁じる失敗は、画像つきの再開を案内するタブを残さない
                ensure!(
                    scene != "post-ok,untagged-ui" || e["browserSession"].is_null(),
                    "A tab was kept for unsupported attachments: {e}"
                );
                ensure!(
                    !trace.iter().any(|e| e["method"] == "DOM.setFileInputFiles"),
                    "A file was chosen: {scene}"
                );
                close(&mut c).await?;
            }
        }
    );
    case!(
        h,
        "An upload that never finishes reports the counts that tell which condition is missing",
        {
            let env = one_account(h)?;
            env.scene("alice", "upload-stall")?;
            let mut c = env
                .spawn(&Opts {
                    upload_wait_ms: Some("1500"),
                    ..Opts::default()
                })
                .await?;
            let e = call_err(
                &c,
                "post_tweet",
                json!({"text":"stalled upload","images":[path_str(&env.png)]}),
            )
            .await?;
            ensure!(
                e["code"] == "IMAGE_UPLOAD_FAILED"
                    && e["stage"] == "image_upload"
                    && e["postAttempted"] == false
                    && e["uploadAttempts"] == 1,
                "Unexpected timeout: {e}"
            );
            let wait = &e["uploadWait"];
            ensure!(
                wait["expected"] == 1
                    && wait["attached"] == 1
                    && wait["finalizedUploads"] == 0
                    && wait["pendingRequests"] == 1
                    && wait["postButtonReady"] == true
                    && wait["postButton"] == "ready"
                    && wait["windowHeight"] == 800,
                "Unexpected uploadWait: {e}"
            );
            ensure!(
                post_clicks(&env.trace("alice")) == 0,
                "Clicked after a timeout"
            );
            close(&mut c).await?;
        }
    );
    case!(
        h,
        "Unrelated queued network events do not hide the upload requests",
        {
            // upload の前に、無関係な要求のイベントが 15000 件溜まる。1 周 1 件の処理では上限までに upload へ届かない
            let env = one_account(h)?;
            env.scene("alice", "network-noise")?;
            let mut c = env
                .spawn(&Opts {
                    upload_wait_ms: Some("5000"),
                    ..Opts::default()
                })
                .await?;
            let v = call_ok(
                &c,
                "post_tweet",
                json!({"text":"noisy network","images":[path_str(&env.png)]}),
            )
            .await?;
            ensure!(v["tweetId"].is_string(), "No post ID: {v}");
            ensure!(
                post_clicks(&env.trace("alice")) == 1,
                "Unexpected click count"
            );
            close(&mut c).await?;
        }
    );
    case!(
        h,
        "An attachment without any upload request fails early without a click",
        {
            let env = one_account(h)?;
            env.scene("alice", "upload-unobserved")?;
            let mut c = env
                .spawn(&Opts {
                    upload_wait_ms: Some("30000"),
                    upload_grace_ms: Some("1500"),
                    ..Opts::default()
                })
                .await?;
            let started = std::time::Instant::now();
            let e = call_err(
                &c,
                "post_tweet",
                json!({"text":"unobserved upload","images":[path_str(&env.png)]}),
            )
            .await?;
            ensure!(
                started.elapsed() < Duration::from_secs(15),
                "Not an early failure: {:?}",
                started.elapsed()
            );
            ensure!(
                e["code"] == "IMAGE_UPLOAD_FAILED"
                    && e["stage"] == "image_upload"
                    && e["postAttempted"] == false
                    && e["uploadAttempts"] == 0,
                "Unexpected failure: {e}"
            );
            let wait = &e["uploadWait"];
            ensure!(
                wait["reason"] == "noUploadRequest"
                    && wait["uploadRequestsSeen"] == 0
                    && wait["attached"] == 1
                    && wait["finalizedUploads"] == 0
                    && wait["pendingRequests"] == 0,
                "Unexpected uploadWait: {e}"
            );
            ensure!(
                post_clicks(&env.trace("alice")) == 0,
                "Clicked after an early failure"
            );
            close(&mut c).await?;
        }
    );
}

/// 投稿ボタンの位置・覆い・ハッシュタグの候補（クリック前の確認）
fn post_button(h: &Arc<Harness>) {
    case!(
        h,
        "A post button below the window is scrolled into view before the click",
        {
            // 長い本文で投稿欄が伸び、投稿ボタンが窓の外にある。クリックの前の確認でスクロールする
            let env = one_account(h)?;
            env.scene("alice", "post-ok,button-offscreen")?;
            let mut c = env.spawn(&Opts::default()).await?;
            let v = call_ok(&c, "post_tweet", json!({"text":"text only"})).await?;
            ensure!(v["tweetId"].is_string(), "No post ID: {v}");
            ensure!(
                post_clicks(&env.trace("alice")) == 1,
                "Expected exactly one click"
            );
            close(&mut c).await?;
        }
    );
    case!(
        h,
        "The post button is scrolled with a margin so a bar fixed at the bottom does not cover it",
        {
            // 窓の下端に固定のバーがある。下端ぎりぎりに寄せると覆われるので、余白を空けてスクロールする
            let env = one_account(h)?;
            env.scene("alice", "post-ok,bottom-bar")?;
            let mut c = env.spawn(&Opts::default()).await?;
            let v = call_ok(
                &c,
                "post_tweet",
                json!({"text":"fixed bar","images":[path_str(&env.png)]}),
            )
            .await?;
            ensure!(v["tweetId"].is_string(), "No post ID: {v}");
            ensure!(
                post_clicks(&env.trace("alice")) == 1,
                "Expected exactly one click"
            );
            close(&mut c).await?;
        }
    );
    case!(
        h,
        "A post button that stays covered is never clicked and the timeout names what covers it",
        {
            let env = one_account(h)?;
            env.scene("alice", "upload-stall,bottom-bar,button-stuck")?;
            let mut c = env
                .spawn(&Opts {
                    upload_wait_ms: Some("1500"),
                    ..Opts::default()
                })
                .await?;
            let e = call_err(
                &c,
                "post_tweet",
                json!({"text":"covered","images":[path_str(&env.png)]}),
            )
            .await?;
            ensure!(
                e["code"] == "IMAGE_UPLOAD_FAILED" && e["postAttempted"] == false,
                "Unexpected timeout: {e}"
            );
            let wait = &e["uploadWait"];
            ensure!(
                wait["postButton"] == "covered"
                    && wait["postButtonReady"] == false
                    && wait["postButtonCoveredBy"] == "BottomBar"
                    && wait["postButtonBottom"] == 800.0
                    && wait["windowHeight"] == 800,
                "Unexpected uploadWait: {e}"
            );
            ensure!(
                post_clicks(&env.trace("alice")) == 0,
                "Clicked a covered button"
            );
            close(&mut c).await?;
        }
    );
    case!(
        h,
        "A post ending in a hashtag closes the suggestions with Escape, then clicks once",
        {
            // 本文が #… で終わると、候補と透明な全画面の壁が出て投稿ボタンを覆う。Escape を1回送ると消える
            let env = one_account(h)?;
            env.scene("alice", "post-ok,hashtag-wall")?;
            let mut c = env.spawn(&Opts::default()).await?;
            let v = call_ok(&c, "post_tweet", json!({"text":"tagged #ClaudeCode"})).await?;
            ensure!(v["tweetId"].is_string(), "No post ID: {v}");
            let trace = env.trace("alice");
            ensure!(post_clicks(&trace) == 1, "Expected exactly one click");
            ensure!(
                escapes(&trace) == 1,
                "Expected one Escape: {}",
                escapes(&trace)
            );
            close(&mut c).await?;
        }
    );
    case!(
        h,
        "A line ending in a hashtag closes the suggestions before Enter, so the text is typed as given",
        {
            let env = one_account(h)?;
            env.scene("alice", "post-ok,hashtag-wall")?;
            let mut c = env.spawn(&Opts::default()).await?;
            let text = "first #ClaudeCode\nplain\n#two\n\nlast";
            let v = call_ok(&c, "post_tweet", json!({"text": text})).await?;
            ensure!(v["tweetId"].is_string(), "No post ID: {v}");
            let trace = env.trace("alice");
            ensure!(post_clicks(&trace) == 1, "Expected exactly one click");
            // #… で終わる2行の改行の前に1回ずつと、入力の直後に1回
            ensure!(
                escapes(&trace) == 3,
                "Expected three Escapes: {}",
                escapes(&trace)
            );
            close(&mut c).await?;
        }
    );
    case!(
        h,
        "With an image, a post ending in a hashtag also closes the suggestions with Escape before the click",
        {
            let env = one_account(h)?;
            env.scene("alice", "post-ok,hashtag-wall")?;
            let mut c = env.spawn(&Opts::default()).await?;
            let v = call_ok(
                &c,
                "post_tweet",
                json!({"text":"tagged #ClaudeCode","images":[path_str(&env.png)]}),
            )
            .await?;
            ensure!(v["tweetId"].is_string(), "No post ID: {v}");
            let trace = env.trace("alice");
            ensure!(post_clicks(&trace) == 1, "Expected exactly one click");
            ensure!(
                escapes(&trace) == 1,
                "Expected one Escape: {}",
                escapes(&trace)
            );
            close(&mut c).await?;
        }
    );
    case!(
        h,
        "Suggestions that Escape cannot close stop the post before the click and say they are open",
        {
            let env = one_account(h)?;
            env.scene("alice", "post-ok,hashtag-wall-stuck")?;
            let mut c = env.spawn(&Opts::default()).await?;
            let e = call_err(&c, "post_tweet", json!({"text":"tagged #ClaudeCode"})).await?;
            ensure!(
                e["code"] == "BROWSER_UNEXPECTED_SCREEN"
                    && e["postAttempted"] == false
                    && e["postButton"] == "covered"
                    && e["typeaheadOpen"] == true,
                "Unexpected error: {e}"
            );
            let trace = env.trace("alice");
            ensure!(post_clicks(&trace) == 0, "Clicked a covered button");
            // 入力の直後に1回、クリック前の確認の前に1回だけ（ループにしない）
            ensure!(
                escapes(&trace) == 2,
                "Expected two Escapes: {}",
                escapes(&trace)
            );
            close(&mut c).await?;
        }
    );
    case!(
        h,
        "Suggestions that open late are closed with Escape and the post is clicked once",
        {
            // 3回目: クリック前の確認の周回。5回目: 送信直前の周回。hover: 移動と押下の間。2回目: 添付の待ち
            for (scene, image) in [
                ("hashtag-late-view=3", false),
                ("hashtag-late-view=5", false),
                ("hashtag-late-hover", false),
                ("hashtag-late-view=2", true),
                ("hashtag-late-hover", true),
            ] {
                let env = one_account(h)?;
                env.scene("alice", &format!("post-ok,{scene}"))?;
                let mut c = env
                    .spawn(&Opts {
                        upload_wait_ms: Some("5000"),
                        ..Opts::default()
                    })
                    .await?;
                let mut args = json!({"text":"tagged #ClaudeCode"});
                if image {
                    args["images"] = json!([path_str(&env.png)]);
                }
                let v = call_ok(&c, "post_tweet", args)
                    .await
                    .with_context(|| format!("scene {scene}, image {image}"))?;
                ensure!(v["tweetId"].is_string(), "No post ID: {v}");
                let trace = env.trace("alice");
                ensure!(post_clicks(&trace) == 1, "Expected one click: {scene}");
                ensure!(
                    escapes(&trace) == 2,
                    "Expected two Escapes for {scene}, image {image}: {}",
                    escapes(&trace)
                );
                close(&mut c).await?;
            }
        }
    );
    case!(
        h,
        "A post removes attachment copies left by a killed process and leaves links alone",
        {
            let env = one_account(h)?;
            env.scene("alice", "post-ok")?;
            let uploads = env.profile("alice")?.join("uploads");
            let left = uploads.join("upload-0000000000000000");
            std::fs::create_dir_all(&left)?;
            std::fs::write(left.join("image-0.png"), b"left")?;
            let outside = env.dir.join("outside");
            std::fs::create_dir_all(&outside)?;
            std::fs::write(outside.join("keep.txt"), b"keep")?;
            let link = uploads.join("upload-link");
            directory_link(&link, &outside)?;
            let mut c = env.spawn(&Opts::default()).await?;
            call_ok(&c, "post_tweet", text_args("sweep")).await?;
            ensure!(!left.exists(), "The leftover copy remains");
            ensure!(
                std::fs::symlink_metadata(&link).is_ok() && outside.join("keep.txt").exists(),
                "The link or its target was removed"
            );
            close(&mut c).await?;
        }
    );
    case!(
        h,
        "The post button is scrolled into view again right before the click",
        {
            // `button-rescroll`: スクロールは要求した呼び出しの間だけ。クリック直前の確認が自分でスクロールしなければ見つからない
            let env = one_account(h)?;
            env.scene("alice", "post-ok,button-offscreen,button-rescroll")?;
            let mut c = env.spawn(&Opts::default()).await?;
            let v = call_ok(
                &c,
                "post_tweet",
                json!({"text":"rescroll","images":[path_str(&env.png)]}),
            )
            .await?;
            ensure!(v["tweetId"].is_string(), "No post ID: {v}");
            ensure!(
                post_clicks(&env.trace("alice")) == 1,
                "Expected exactly one click"
            );
            close(&mut c).await?;
        }
    );
    case!(
        h,
        "With an image, a post button below the window is scrolled into view while waiting for the upload",
        {
            // 画像のプレビューで投稿欄が伸び、投稿ボタンが窓の外にある。添付の完了の判定でスクロールする
            let env = one_account(h)?;
            env.scene("alice", "post-ok,button-offscreen")?;
            let mut c = env.spawn(&Opts::default()).await?;
            let v = call_ok(
                &c,
                "post_tweet",
                json!({"text":"with image","images":[path_str(&env.png)]}),
            )
            .await?;
            ensure!(v["tweetId"].is_string(), "No post ID: {v}");
            ensure!(
                post_clicks(&env.trace("alice")) == 1,
                "Expected exactly one click"
            );
            close(&mut c).await?;
        }
    );
    case!(
        h,
        "A post button that stays below the window is never clicked and the timeout says why",
        {
            let env = one_account(h)?;
            env.scene("alice", "upload-stall,button-offscreen,button-stuck")?;
            let mut c = env
                .spawn(&Opts {
                    upload_wait_ms: Some("1500"),
                    ..Opts::default()
                })
                .await?;
            let e = call_err(
                &c,
                "post_tweet",
                json!({"text":"stuck below","images":[path_str(&env.png)]}),
            )
            .await?;
            ensure!(
                e["code"] == "IMAGE_UPLOAD_FAILED" && e["postAttempted"] == false,
                "Unexpected timeout: {e}"
            );
            let wait = &e["uploadWait"];
            ensure!(
                wait["postButton"] == "notVisible"
                    && wait["postButtonReady"] == false
                    && wait["postButtonTop"] == 1100.0
                    && wait["postButtonBottom"] == 1140.0
                    && wait["windowHeight"] == 800,
                "Unexpected uploadWait: {e}"
            );
            ensure!(
                post_clicks(&env.trace("alice")) == 0,
                "Clicked a button that was never in the window"
            );
            close(&mut c).await?;
        }
    );
}

/// 画像のファイル選択と一時フォルダー
fn image_files(h: &Arc<Harness>) {
    case!(
        h,
        "Without exactly one file input in the composer nothing is selected or sent",
        {
            let env = one_account(h)?;
            env.scene("alice", "file-input-missing")?;
            let mut c = env.spawn(&Opts::default()).await?;
            let e = call_err(
                &c,
                "post_tweet",
                json!({"text":"no input","images":[path_str(&env.png)]}),
            )
            .await?;
            ensure!(e["postAttempted"] == false, "Unexpected failure: {e}");
            ensure!(e["uploadAttempts"] == 0, "Unexpected failure: {e}");
            let trace = env.trace("alice");
            ensure!(post_clicks(&trace) == 0, "Clicked without an input");
            ensure!(
                trace.iter().all(|x| x["method"] != "DOM.setFileInputFiles"),
                "Files were selected without an input"
            );
            close(&mut c).await?;
        }
    );
    case!(
        h,
        "Four images are selected in order and match the source files",
        {
            let env = one_account(h)?;
            env.scene("alice", "post-ok")?;
            let mut paths = vec![];
            let mut expected = vec![];
            for i in 0..4u8 {
                let path = env.dir.join(format!("source-{i}.png"));
                let mut bytes = vec![137u8, 80, 78, 71, 13, 10, 26, 10];
                bytes.extend_from_slice(format!("image-order-{i}").as_bytes());
                std::fs::write(&path, &bytes)?;
                expected.push(hex::encode(<sha2::Sha256 as sha2::Digest>::digest(&bytes)));
                paths.push(path_str(&path));
            }
            let mut c = env.spawn(&Opts::default()).await?;
            let v = call_ok(
                &c,
                "post_tweet",
                json!({"text":"four images","images":paths}),
            )
            .await?;
            ensure!(v["tweetId"].is_string(), "No post ID: {v}");
            let trace = env.trace("alice");
            let hashes: Vec<String> = trace
                .iter()
                .filter(|x| x["event"] == "files")
                .flat_map(|x| x["hashes"].as_array().cloned().unwrap_or_default())
                .filter_map(|h| h.as_str().map(str::to_string))
                .collect();
            ensure!(hashes == expected, "Selected images differ: {hashes:?}");
            ensure!(post_clicks(&trace) == 1);
            close(&mut c).await?;
        }
    );
    case!(h, "An upload failure is not retried and sends nothing", {
        let env = one_account(h)?;
        env.scene("alice", "upload-fail")?;
        let mut c = env.spawn(&Opts::default()).await?;
        let e = call_err(
            &c,
            "post_tweet",
            json!({"text":"image failure","images":[path_str(&env.png)]}),
        )
        .await?;
        ensure!(
            e["code"] == "IMAGE_UPLOAD_FAILED"
                && e["stage"] == "image_upload"
                && e["postAttempted"] == false,
            "Unexpected upload failure: {e}"
        );
        let trace = env.trace("alice");
        ensure!(post_clicks(&trace) == 0, "Clicked after an upload failure");
        ensure!(
            trace
                .iter()
                .filter(|x| x["method"] == "DOM.setFileInputFiles")
                .count()
                == 1,
            "The upload was retried"
        );
        let staged = std::fs::read_dir(env.profile("alice")?.join("uploads"))
            .map(|d| d.count())
            .unwrap_or(0);
        ensure!(staged == 0, "A staged image was left behind");
        close(&mut c).await?;
    });
    case!(
        h,
        "An image post attaches once and removes the staged image",
        {
            let env = one_account(h)?;
            env.scene("alice", "post-ok")?;
            let mut c = env.spawn(&Opts::default()).await?;
            let v = call_ok(
                &c,
                "post_tweet",
                json!({"text":"image post","images":[path_str(&env.png)]}),
            )
            .await?;
            ensure!(v["tweetId"].is_string(), "No post ID: {v}");
            let trace = env.trace("alice");
            ensure!(post_clicks(&trace) == 1);
            ensure!(
                trace
                    .iter()
                    .filter(|x| x["method"] == "DOM.setFileInputFiles")
                    .count()
                    == 1
            );
            let staged = std::fs::read_dir(env.profile("alice")?.join("uploads"))
                .map(|d| d.count())
                .unwrap_or(0);
            ensure!(staged == 0, "A staged image was left behind");
            close(&mut c).await?;
        }
    );
}

fn selection(h: &Arc<Harness>) {
    case!(
        h,
        "Account selection: omitted, explicit and invalid settings",
        {
            // 省略は既定、明示は指定のアカウントへ投稿する。
            let env = h.env(&[("main", "alice"), ("other", "bobby")], Some("main"))?;
            env.scene("alice", "post-ok")?;
            env.scene("bobby", "post-ok")?;
            let mut c = env.spawn(&Opts::default()).await?;
            let v = call_ok(&c, "post_tweet", text_args("omitted account")).await?;
            ensure!(v["account"] == "main");
            let v = call_ok(
                &c,
                "post_tweet",
                json!({"text":"explicit","account":"other"}),
            )
            .await?;
            ensure!(v["account"] == "other");
            ensure!(post_clicks(&env.trace("alice")) == 1 && post_clicks(&env.trace("bobby")) == 1);
            close(&mut c).await?;
            // 起動時の指定は、既定より優先する。
            let env = h.env(&[("main", "alice"), ("other", "bobby")], Some("main"))?;
            env.scene("alice", "post-ok")?;
            env.scene("bobby", "post-ok")?;
            let opts = Opts {
                account_arg: Some("other"),
                ..Opts::default()
            };
            let mut c = env.spawn(&opts).await?;
            let v = call_ok(&c, "post_tweet", text_args("startup account")).await?;
            ensure!(v["account"] == "other", "Startup account ignored: {v}");
            ensure!(post_clicks(&env.trace("alice")) == 0);
            close(&mut c).await?;
            // 不正な既定は、アカウントを省いた投稿を止める。ブラウザは起動しない。
            let env = h.env(&[("main", "alice"), ("other", "bobby")], Some("gone"))?;
            let mut c = env.spawn(&Opts::default()).await?;
            let e = call_err(&c, "post_tweet", text_args("invalid default")).await?;
            ensure!(e["code"].is_string());
            ensure!(env.trace("alice").is_empty() && env.trace("bobby").is_empty());
            close(&mut c).await?;
            // 不正なユーザー名。
            let env = h.env(&[("bad", "bad name!")], Some("bad"))?;
            let mut c = env.spawn(&Opts::default()).await?;
            let e = call_err(&c, "post_tweet", text_args("invalid user")).await?;
            ensure!(e["code"] == "ACCOUNT_INVALID", "Unexpected error: {e}");
            close(&mut c).await?;
        }
    );
    case!(
        h,
        "A default account changed during the run applies to the next call",
        {
            let env = h.env(&[("main", "alice"), ("other", "bobby")], Some("main"))?;
            env.scene("alice", "post-ok")?;
            env.scene("bobby", "post-ok")?;
            let opts = Opts {
                hooks: Some(json!({"mutate_default_after_first_read":"other"})),
                ..Opts::default()
            };
            let mut c = env.spawn(&opts).await?;
            let first = call_ok(&c, "post_tweet", text_args("before the change")).await?;
            let second = call_ok(&c, "post_tweet", text_args("after the change")).await?;
            ensure!(
                first["account"] == "main" && second["account"] == "other",
                "Unexpected accounts: {first} {second}"
            );
            close(&mut c).await?;
        }
    );
}

fn cancellation(h: &Arc<Harness>) {
    case!(
        h,
        "Cancelling before the click leaves the post unsent and not cooled down",
        {
            let env = one_account(h)?;
            env.scene("alice", "slow-home=4000")?;
            let result_path = env.dir.join("cancel-result.json");
            let opts = Opts {
                guard_minute_ms: Some(MINUTE_MS),
                hooks: Some(json!({"result_path": path_str(&result_path)})),
                ..Opts::default()
            };
            let mut c = env.spawn(&opts).await?;
            let pending = c
                .start_request(
                    "tools/call",
                    json!({"name":"post_tweet","arguments":text_args("cancelled post")}),
                )
                .await?;
            eventually("the page navigation", || {
                has_method(&env.trace("alice"), "Page.navigate")
            })
            .await?;
            c.cancel(pending.id).await?;
            eventually("the cancelled result", || result_path.exists()).await?;
            let code: Value = serde_json::from_slice(&std::fs::read(&result_path)?)?;
            ensure!(
                code["code"] == "CANCELLED_BEFORE_POST",
                "Unexpected: {code}"
            );
            ensure!(
                post_clicks(&env.trace("alice")) == 0,
                "Clicked after a cancel"
            );
            drop(pending);
            env.scene("alice", "post-ok")?;
            let v = call_ok(&c, "post_tweet", text_args("after the cancel")).await?;
            ensure!(v["tweetId"].is_string(), "No post after a cancel: {v}");
            close(&mut c).await?;
        }
    );
    case!(
        h,
        "Cancelling after the click is uncertain and does not cool down",
        {
            let env = one_account(h)?;
            env.scene("alice", "post-hold")?;
            let result_path = env.dir.join("cancel-result.json");
            let opts = Opts {
                guard_minute_ms: Some(LONG_MINUTE_MS),
                response_wait_ms: Some("60000"),
                hooks: Some(json!({"result_path": path_str(&result_path)})),
                ..Opts::default()
            };
            let mut c = env.spawn(&opts).await?;
            let pending = c
                .start_request(
                    "tools/call",
                    json!({"name":"post_tweet","arguments":text_args("held post")}),
                )
                .await?;
            eventually("the click", || post_clicks(&env.trace("alice")) == 1).await?;
            c.cancel(pending.id).await?;
            eventually("the cancelled result", || result_path.exists()).await?;
            let code: Value = serde_json::from_slice(&std::fs::read(&result_path)?)?;
            ensure!(code["code"] == "POST_UNCERTAIN", "Unexpected: {code}");
            drop(pending);
            env.release("alice")?;
            // 成否不明には冷却を付けない。呼び直しは新しい呼び出しとして通る。
            env.scene("alice", "post-ok")?;
            call_ok(&c, "post_tweet", text_args("after the held post")).await?;
            ensure!(post_clicks(&env.trace("alice")) == 2, "No second click");
            close(&mut c).await?;
        }
    );
}

fn guard_cases(h: &Arc<Harness>) {
    case!(
        h,
        "Post cooldown is shared by MCP processes and ends on schedule",
        {
            let env = one_account(h)?;
            env.scene("alice", "post-429")?;
            // 1分を0.2秒に縮める（レート制限の15分は3秒）
            let quick = Opts {
                guard_minute_ms: Some("200"),
                ..Opts::default()
            };
            let mut a = env.spawn(&quick).await?;
            let mut b = env.spawn(&quick).await?;
            let rejected = call_err(&a, "post_tweet", text_args("guard shared one")).await?;
            ensure!(rejected["cooldownReason"] == "rate_limit", "{rejected}");
            env.scene("alice", "post-ok")?;
            let before = env.trace("alice").len();
            let e = call_err(&b, "post_tweet", text_args("guard shared two")).await?;
            let retry_after = check_cooldown(&e, "rate_limit", 5)?;
            unchanged(&env, "alice", before)?;
            guard_files(&env, &["guard shared", "alice"])?;
            wait_until(&retry_after).await?;
            call_ok(&b, "post_tweet", text_args("guard shared three")).await?;
            ensure!(post_clicks(&env.trace("alice")) == 2);
            close(&mut a).await?;
            close(&mut b).await?;
        }
    );
    case!(
        h,
        "Post from another process during a send is stopped as in progress",
        {
            let env = one_account(h)?;
            env.scene("alice", "post-hold")?;
            let held = Opts {
                guard_minute_ms: Some(MINUTE_MS),
                response_wait_ms: Some("60000"),
                ..Opts::default()
            };
            let mut a = env.spawn(&held).await?;
            let mut b = env.spawn(&guard_opts()).await?;
            let pending = a
                .start_request(
                    "tools/call",
                    json!({"name":"post_tweet","arguments":text_args("guard busy one")}),
                )
                .await?;
            eventually("the click", || post_clicks(&env.trace("alice")) == 1).await?;
            // 押下の後の離す操作などが記録されきってから数える（A は応答の保留で止まっている）。
            let before = settled_len(&env, "alice").await;
            let e = call_err(&b, "post_tweet", text_args("guard busy two")).await?;
            check_cooldown(&e, "post_in_progress", 1)?;
            unchanged(&env, "alice", before)?;
            env.release("alice")?;
            let done = parse(&pending.wait_timeout(Duration::from_secs(30)).await?)?;
            ensure!(!done.is_error, "The held post failed: {}", done.v);
            // 送信が終わると排他は放され、冷却は付かず次の投稿が通る。
            env.scene("alice", "post-ok")?;
            call_ok(&b, "post_tweet", text_args("guard busy three")).await?;
            ensure!(post_clicks(&env.trace("alice")) == 2);
            guard_files(&env, &["guard busy", "alice"])?;
            close(&mut a).await?;
            close(&mut b).await?;
        }
    );
    case!(h, "Process killed during a send leaves no cooldown", {
        let env = one_account(h)?;
        env.scene("alice", "post-hold")?;
        let held = Opts {
            guard_minute_ms: Some(MINUTE_MS),
            response_wait_ms: Some("60000"),
            ..Opts::default()
        };
        let mut a = env.spawn(&held).await?;
        let pending = a
            .start_request(
                "tools/call",
                json!({"name":"post_tweet","arguments":text_args("guard killed one")}),
            )
            .await?;
        eventually("the click", || post_clicks(&env.trace("alice")) == 1).await?;
        a.kill().await?;
        drop(pending);
        let _ = a.close().await;
        // 取り残された偽 Chrome も終わらせる。
        let trace = env.trace("alice");
        for pid in trace.iter().filter(|e| e["event"] == "launch") {
            if let Some(pid) = pid["pid"].as_u64() {
                crate::kill::kill_pid(pid as u32);
            }
        }
        let states = guard_files(&env, &["guard killed", "alice"])?;
        ensure!(
            states.iter().any(|s| s.contains("\"inFlight\":{")),
            "inFlight was not left behind: {states:?}"
        );
        // 取り残された送信中の印は冷却にならず、消えて次の投稿が通る。
        env.scene("alice", "post-ok")?;
        let mut b = env.spawn(&guard_opts()).await?;
        call_ok(&b, "post_tweet", text_args("guard killed two")).await?;
        close(&mut b).await?;
    });
    case!(
        h,
        "An automation rejection starts a cooldown and the next post is not sent",
        {
            let env = one_account(h)?;
            env.scene("alice", "post-226")?;
            let mut a = env.spawn(&guard_opts()).await?;
            let e = call_err(&a, "post_tweet", text_args("guard rejected one")).await?;
            ensure!(
                e["stage"] == "post_creation"
                    && e["postAttempted"] == true
                    && e["xRejected"] == true
                    && e["cooldownReason"] == "automation_suspected",
                "Unexpected rejection: {e}"
            );
            no_fakes(&e.to_string())?;
            check_retry(&e, 180)?;
            ensure!(e["retryAfterSeconds"].as_u64().unwrap_or(0) >= 170);
            ensure!(post_clicks(&env.trace("alice")) == 1);
            env.scene("alice", "post-ok")?;
            let before = env.trace("alice").len();
            let again = call_err(&a, "post_tweet", text_args("guard rejected two")).await?;
            let retry_after = check_cooldown(&again, "automation_suspected", 180)?;
            ensure!(retry_after == e["retryAfter"], "Retry time changed");
            unchanged(&env, "alice", before)?;
            guard_files(&env, &["guard rejected", "alice"])?;
            close(&mut a).await?;
        }
    );
    case!(
        h,
        "Guard state and CLI status never show secrets or provider text",
        {
            let env = one_account(h)?;
            env.scene("alice", "post-226")?;
            let mut a = env.spawn(&long_guard_opts()).await?;
            let e = call_err(&a, "post_tweet", text_args("guard files one")).await?;
            ensure!(e["cooldownReason"] == "automation_suspected");
            env.scene("alice", "post-ok")?;
            let e = call_err(&a, "post_tweet", text_args("guard files two")).await?;
            check_cooldown(&e, "automation_suspected", 1800)?;
            guard_files(&env, &["guard files", "alice"])?;
            close(&mut a).await?;
            // CLI は隔離した状態ルートの冷却を表示する。解除は確認入力なしで、端末でなくてもすぐ終わる（終了コード0）。
            let (code, out, err) = guard_cli(&env.state, &["status"]).await?;
            ensure!(code == 0, "status failed: {code}: {err}");
            ensure!(
                out.contains("cooling down") && out.contains("automation_suspected"),
                "status does not show the cooldown: {out}"
            );
            let (code, out_clear, err) = guard_cli(&env.state, &["clear"]).await?;
            ensure!(code == 0, "clear failed: {code}: {err}");
            let (code, status_after, err_after) = guard_cli(&env.state, &["status"]).await?;
            ensure!(
                code == 0 && !status_after.contains("cooling down"),
                "The cooldown was not cleared: {code}: {status_after}: {err_after}"
            );
            let root = env.state.display().to_string();
            for text in [&out, &out_clear, &err] {
                let shown = text.replace(&root, "");
                no_fakes(&shown)?;
                ensure!(!shown.to_lowercase().contains("alice"));
            }
            guard_files(&env, &["guard files", "alice"])?;
        }
    );
    case!(
        h,
        "An X rate limit rejection counts as a strike with a fixed cooldown",
        {
            let env = one_account(h)?;
            env.scene("alice", "post-429")?;
            let mut a = env.spawn(&long_guard_opts()).await?;
            let e = call_err(&a, "post_tweet", text_args("guard limit one")).await?;
            ensure!(
                e["code"] == "API_HTTP_ERROR"
                    && e["stage"] == "post_creation"
                    && e["postAttempted"] == true
                    && e["xRejected"] == true
                    && e["cooldownReason"] == "rate_limit",
                "Unexpected rate limit response: {e}"
            );
            check_retry(&e, 150)?;
            ensure!(
                e["retryAfterSeconds"].as_u64().unwrap_or(0) >= 130,
                "Rate limit cooldown is shorter than 15 minutes: {e}"
            );
            no_fakes(&e.to_string())?;
            close(&mut a).await?;
            let states = guard_files(&env, &["guard limit", "alice"])?;
            let state: Value = serde_json::from_str(&states[0])?;
            ensure!(
                state["strikes"] == 1 && state["cooldown"]["reason"] == "rate_limit",
                "Unexpected strikes: {state}"
            );
        }
    );
    case!(
        h,
        "Guard state and status hide the user name when the account name only contains it",
        {
            // 設定名 `alice_main` は、X のユーザー名 `Alice` と一致はしないが含む。
            let env = h.env(&[("alice_main", "Alice")], Some("alice_main"))?;
            env.scene("Alice", "post-ok")?;
            let mut a = env.spawn(&long_guard_opts()).await?;
            call_ok(&a, "post_tweet", text_args("guard label one")).await?;
            close(&mut a).await?;
            let states = guard_files(&env, &["guard label", "alice_main", "Alice"])?;
            let state: Value = serde_json::from_str(&states[0])?;
            ensure!(state["account"] == "<user>", "Unexpected label: {state}");
            let (code, out, err) = guard_cli(&env.state, &["status"]).await?;
            ensure!(code == 0, "status failed: {code}: {err}");
            let shown = out.replace(&env.state.display().to_string(), "");
            ensure!(
                shown.contains("<user>") && !shown.to_lowercase().contains("alice"),
                "status shows the user name: {out}"
            );
            ensure!(!err.to_lowercase().contains("alice"));
        }
    );
    case!(
        h,
        "Guard state written by a newer schema refuses the post and stays unchanged",
        {
            let env = one_account(h)?;
            env.scene("alice", "post-ok")?;
            let mut a = env.spawn(&long_guard_opts()).await?;
            call_ok(&a, "post_tweet", text_args("guard newer one")).await?;
            close(&mut a).await?;
            let mut files = vec![];
            collect_files(&env.state.join("post-guard"), &mut files)?;
            let state_file = files
                .iter()
                .find(|file| file.extension().is_some_and(|e| e == "json"))
                .context("No guard state file")?
                .clone();
            let mut value: Value = serde_json::from_slice(&std::fs::read(&state_file)?)?;
            value["schema"] = json!(999);
            let newer = serde_json::to_vec(&value)?;
            std::fs::write(&state_file, &newer)?;
            let mut b = env.spawn(&long_guard_opts()).await?;
            let before = env.trace("alice").len();
            let e = call_err(&b, "post_tweet", text_args("guard newer two")).await?;
            check_cooldown(&e, "guard_state_reset", 150)?;
            unchanged(&env, "alice", before)?;
            close(&mut b).await?;
            ensure!(
                std::fs::read(&state_file)? == newer,
                "The newer state file was changed"
            );
            let mut after = vec![];
            collect_files(&env.state.join("post-guard"), &mut after)?;
            ensure!(
                after
                    .iter()
                    .all(|file| file.extension().is_none_or(|e| e != "tmp")),
                "A temporary file was left behind: {after:?}"
            );
        }
    );
}

const LOGIN_ENTRY: &str = "https://x.com/i/flow/login";

/// ログイン用の Chrome は、ログインの入口だけを開く普通の Chrome（ポートなし・`--disable-*` なし）で、
/// そこへは一度も CDP で繋がない。本人確認は、その後に起動する画面なしの Chrome が行う。
fn check_login_window_was_plain(trace: &[Value]) -> Result<()> {
    let launches: Vec<&Value> = trace.iter().filter(|e| e["event"] == "launch").collect();
    ensure!(launches.len() == 2, "Unexpected launches: {launches:?}");
    let window = launches[0];
    ensure!(
        window["debugPort"] == false && window["headless"] == false && window["url"] == LOGIN_ENTRY,
        "The login window was not a plain Chrome on the login entry: {window}"
    );
    ensure!(
        window["flags"]
            == json!([
                "--user-data-dir",
                "--no-first-run",
                "--no-default-browser-check"
            ]),
        "Unexpected login window flags: {}",
        window["flags"]
    );
    let verifier = launches[1];
    ensure!(
        verifier["debugPort"] == true && verifier["headless"] == true,
        "The sign-in check did not use the headless Chrome: {verifier}"
    );
    // 画面ありの窓が終わった後（2回目の起動より前）には、CDP のメソッドが1つも無い。
    let second = trace
        .iter()
        .position(|e| std::ptr::eq(e, verifier))
        .context("The second launch is missing")?;
    ensure!(
        trace[..second].iter().all(|e| e["method"].is_null()),
        "A CDP command was sent to the login window"
    );
    Ok(())
}

fn login_cases(h: &Arc<Harness>) {
    case!(
        h,
        "plumivox --login waits for the window to close, then exits 0 when the signed-in user matches",
        {
            let env = one_account(h)?;
            env.scene("alice", "plain-exit=2500")?;
            let started = std::time::Instant::now();
            let (code, stdout, _) = env.login_output("main").await?;
            ensure!(code == 0, "Unexpected exit code: {code}");
            // 窓が閉じる（偽 Chrome が終わる）まで待った。
            ensure!(
                started.elapsed() >= Duration::from_millis(2400),
                "The login did not wait for the window: {:?}",
                started.elapsed()
            );
            // macOS では窓を閉じても Chrome が終わらないので、Cmd+Q で終了するよう案内する。
            let wait_hint = if cfg!(target_os = "macos") {
                "quit Chrome with Cmd+Q"
            } else {
                "close the Chrome window"
            };
            ensure!(
                stdout.contains(wait_hint) && stdout.contains("Signed in as @alice"),
                "Unexpected output: {stdout}"
            );
            let trace = env.trace("alice");
            check_login_window_was_plain(&trace)?;
            ensure!(post_clicks(&trace) == 0);
        }
    );
    #[cfg(unix)]
    {
        case!(
            h,
            "A terminal Ctrl+C (SIGINT to the foreground process group) cancels --login but does not reach the login Chrome",
            {
                let env = one_account(h)?;
                // 窓は閉じられないまま（取り残し防止の上限まで）開いている普通の Chrome
                env.scene("alice", "")?;
                let profile = env.profile("alice")?;
                let (code, _, stderr, chrome, survived) =
                    env.login_interrupted("main", &profile).await?;
                ensure!(code == 1, "Unexpected exit code: {code}: {stderr}");
                ensure!(
                    stderr.contains("Cancelled. Chrome is still open"),
                    "Unexpected message: {stderr}"
                );
                ensure!(
                    survived,
                    "The login Chrome (pid {chrome}) died with plumivox's process group"
                );
            }
        );
    }
    login_account_cases(h);
    case!(
        h,
        "plumivox --login exits 1 when the window was closed without signing in",
        {
            let env = one_account(h)?;
            env.scene("alice", "plain-exit=1000,login-wall")?;
            let (code, _, stderr) = env.login_output("main").await?;
            ensure!(code == 1, "Unexpected exit code: {code}");
            ensure!(
                stderr.contains("Not signed in to X as @alice"),
                "Unexpected message: {stderr}"
            );
            check_login_window_was_plain(&env.trace("alice"))?;
        }
    );
    case!(
        h,
        "plumivox --login exits 3 when a different account is signed in",
        {
            let env = one_account(h)?;
            env.scene("alice", "plain-exit=1000,account-mismatch")?;
            let (code, _, stderr) = env.login_output("main").await?;
            ensure!(code == 3, "Unexpected exit code: {code}");
            ensure!(
                stderr.contains("signed in as @someone_else")
                    && stderr.contains("sign out of @someone_else"),
                "The different account was not reported: {stderr}"
            );
            check_login_window_was_plain(&env.trace("alice"))?;
        }
    );
    case!(
        h,
        "plumivox --login exits 3 and says it could not confirm when the screen gives no sign",
        {
            let env = one_account(h)?;
            env.scene("alice", "plain-exit=500,no-profile-link")?;
            let (code, _, stderr) = env.login_output("main").await?;
            ensure!(code == 3, "Unexpected exit code: {code}");
            ensure!(
                stderr.contains("could not confirm that @alice is the signed-in account"),
                "Unexpected message: {stderr}"
            );
            check_login_window_was_plain(&env.trace("alice"))?;
        }
    );
    case!(
        h,
        "plumivox --login exits 1 and reports the hand-over when the window passes to another Chrome",
        {
            let env = one_account(h)?;
            env.scene("alice", "handoff")?;
            let (code, _, stderr) = env.login_output("main").await?;
            ensure!(code == 1, "Unexpected exit code: {code}");
            ensure!(
                stderr.contains("Another Chrome is already using this Plumivox profile"),
                "Unexpected message: {stderr}"
            );
            // 本人確認の画面なしの Chrome は起動していない（記録にある起動は、印を持った別の偽 Chrome の1回だけ）。
            let trace = env.trace("alice");
            let headless_launches = trace
                .iter()
                .filter(|e| e["event"] == "launch" && e["headless"] == true)
                .count();
            ensure!(headless_launches == 0, "The sign-in check was started");
        }
    );
    case!(
        h,
        "plumivox --login exits 1 without opening a window when another Chrome uses the profile",
        {
            let env = one_account(h)?;
            env.scene("alice", "")?;
            let dir = env.profile("alice")?;
            let mut other = std::process::Command::new(FAKE_CHROME);
            other
                .arg(format!("--user-data-dir={}", dir.display()))
                .arg("--remote-debugging-port=0")
                .env("PLUMIVOX_FAKE_CHROME_SCENARIO", "no-debug-port")
                .env("PLUMIVOX_FAKE_CHROME_MAX_SECONDS", "60")
                .env("PLUMIVOX_BROWSER_E2E_OUTPUT_DIR", &env.traces)
                .stdin(Stdio::null())
                .stdout(Stdio::null())
                .stderr(Stdio::null());
            #[cfg(windows)]
            {
                use std::os::windows::process::CommandExt;
                other.creation_flags(0x0800_0000);
            }
            let mut other = other.spawn()?;
            let started = std::time::Instant::now();
            while !plumivox::browser::launcher::profile_in_use(&dir) {
                ensure!(
                    started.elapsed() < Duration::from_secs(10),
                    "The other Chrome did not take the profile"
                );
                tokio::time::sleep(Duration::from_millis(50)).await;
            }
            let result = env.login_output("main").await;
            let _ = other.kill();
            let _ = other.wait();
            let (code, _, stderr) = result?;
            ensure!(code == 1, "Unexpected exit code: {code}");
            ensure!(
                stderr.contains("cannot be controlled"),
                "Unexpected message: {stderr}"
            );
            // 起動したのは、使用中を作った偽 Chrome の1回だけ（新しい窓を開いていない）。
            let launches = env
                .trace("alice")
                .iter()
                .filter(|e| e["event"] == "launch")
                .count();
            ensure!(launches == 1, "A second Chrome was started: {launches}");
        }
    );
}

/// MCP の `login_account`: 普通の Chrome の窓を開いて、窓が閉じるのは待たずに返す。
fn login_account_cases(h: &Arc<Harness>) {
    case!(
        h,
        "login_account opens a plain Chrome window without waiting, and check_session works once the window is closed",
        {
            let env = one_account(h)?;
            env.scene("alice", "plain-exit=8000")?;
            let dir = env.profile("alice")?;
            let mut c = env.spawn(&Opts::default()).await?;
            let opened = call_ok(&c, "login_account", json!({})).await?;
            // 窓はまだ開いている（閉じるのを待たずに返した）。応答には設定名とユーザー名が付き、資格情報の欄は無い。
            ensure!(
                plumivox::browser::launcher::profile_in_use(&dir),
                "login_account waited for the window to close"
            );
            ensure!(
                opened["windowOpened"] == true
                    && opened["account"] == "main"
                    && opened["userName"] == "alice"
                    && opened["nextStep"].as_str().is_some_and(|s| {
                        s.contains("@alice")
                            && s.contains("check_session")
                            && s.contains("Cmd+Q")
                            && !s.contains("plumivox --login")
                    }),
                "Unexpected login_account result: {opened}"
            );
            // 窓が開いている間は、ほかのツールも 2 回目の窓も BROWSER_PROFILE_IN_USE（追加の起動も接続もしない）。
            for tool in ["check_session", "login_account"] {
                let e = call_err(&c, tool, json!({})).await?;
                ensure!(
                    e["code"] == "BROWSER_PROFILE_IN_USE"
                        && e["account"] == "main"
                        && e["nextStep"]
                            .as_str()
                            .is_some_and(|s| s.contains("login_account") && s.contains("Cmd+Q")),
                    "Unexpected failure while the window is open ({tool}): {e}"
                );
            }
            let trace = env.trace("alice");
            ensure!(launches(&trace) == 1, "Unexpected launches: {trace:?}");
            ensure!(
                trace[0]["debugPort"] == false
                    && trace[0]["headless"] == false
                    && trace[0]["url"] == LOGIN_ENTRY
                    && trace[0]["flags"]
                        == json!([
                            "--user-data-dir",
                            "--no-first-run",
                            "--no-default-browser-check"
                        ]),
                "The login window was not a plain Chrome on the login entry: {}",
                trace[0]
            );
            ensure!(
                trace.iter().all(|e| e["method"].is_null()),
                "A CDP command was sent to the login window"
            );
            // 利用者が窓を閉じた後は、画面なしの Chrome で本人確認ができる。
            eventually("the login window to close", || {
                !plumivox::browser::launcher::profile_in_use(&dir)
            })
            .await?;
            let checked = call_ok(&c, "check_session", json!({})).await?;
            ensure!(
                checked["signedIn"] == true && checked["userMatches"] == true,
                "Unexpected check_session result: {checked}"
            );
            check_login_window_was_plain(&env.trace("alice"))?;
            ensure!(post_clicks(&env.trace("alice")) == 0);
            close(&mut c).await?;
        }
    );
    case!(
        h,
        "login_account creates the missing profile and names the account to sign in as",
        {
            let env = h.env(&[("one", "alice"), ("two", "bobby")], Some("one"))?;
            let mut c = env
                .spawn(&Opts {
                    fake_chrome_seconds: Some("3"),
                    ..Opts::default()
                })
                .await?;
            let listed = call_ok(&c, "list_accounts", json!({})).await?;
            ensure!(
                listed["accounts"]
                    .as_array()
                    .is_some_and(|a| a.iter().all(|x| x["browserProfile"] == "missing")),
                "A profile existed before login_account: {listed}"
            );
            let opened = call_ok(&c, "login_account", json!({"account":"two"})).await?;
            ensure!(
                opened["account"] == "two"
                    && opened["userName"] == "bobby"
                    && opened["nextStep"]
                        .as_str()
                        .is_some_and(|s| s.contains("@bobby")),
                "Unexpected login_account result: {opened}"
            );
            let listed = call_ok(&c, "list_accounts", json!({})).await?;
            let state = |name: &str| {
                listed["accounts"]
                    .as_array()
                    .and_then(|a| a.iter().find(|x| x["account"] == name))
                    .map(|x| x["browserProfile"].clone())
            };
            ensure!(
                state("two") == Some(json!("present")) && state("one") == Some(json!("missing")),
                "Only the chosen account gets a profile: {listed}"
            );
            ensure!(launches(&env.trace("alice")) == 0 && launches(&env.trace("bobby")) == 1);
            // 偽 Chrome が自分から終わるまで待つ（ケースの片付けの前に）
            let dir = env.profile("bobby")?;
            eventually("the fake Chrome to end by itself", || {
                !plumivox::browser::launcher::profile_in_use(&dir)
            })
            .await?;
            close(&mut c).await?;
        }
    );
    case!(
        h,
        "login_account fails without a headless Chrome when the window passes to another Chrome",
        {
            let env = one_account(h)?;
            env.scene("alice", "handoff")?;
            let dir = env.profile("alice")?;
            let mut c = env.spawn(&Opts::default()).await?;
            let e = call_err(&c, "login_account", json!({})).await?;
            ensure!(e["code"] == "BROWSER_PROFILE_IN_USE", "Unexpected: {e}");
            let headless = env
                .trace("alice")
                .iter()
                .filter(|e| e["event"] == "launch" && e["headless"] == true)
                .count();
            ensure!(headless == 0, "A headless Chrome was started");
            eventually("the other fake Chrome to end", || {
                !plumivox::browser::launcher::profile_in_use(&dir)
            })
            .await?;
            close(&mut c).await?;
        }
    );
    case!(
        h,
        "login_account is refused for an unknown account and does not open Chrome",
        {
            let env = one_account(h)?;
            env.scene("alice", "plain-exit=500")?;
            let mut c = env.spawn(&Opts::default()).await?;
            let e = call_err(&c, "login_account", json!({"account":"nobody"})).await?;
            ensure!(e["code"] == "ACCOUNT_UNKNOWN", "Unexpected: {e}");
            ensure!(launches(&env.trace("alice")) == 0, "Chrome was started");
            close(&mut c).await?;
        }
    );
}
