//! 固定手順が想定外の画面で止まったときの `browser_snapshot`・`browser_action`・投稿の再開の試験（偽 Chrome）。
//! 偽 Chrome の場面 `unexpected-dialog`（閉じるまで覆いが出る）・`dialog-once`（最初のホームの読み込みだけ覆いが出る）を使う。
//! 拒否の試験は、偽 Chrome へ入力の CDP 要求（`Input.*`）が1件も届かないことを記録で確かめる。
use super::browser_post_cases::{close, collect_files, no_fakes, scan_state, text_args};
use super::*;

const MINUTE_MS: &str = "1000";
const DIALOG: &str = "unexpected-dialog,post-ok";
const DIALOG_ONCE: &str = "dialog-once,post-ok";
/// 2回目の投稿を X が 429 で拒否する場面（レート制限の冷却が付く）
const DIALOG_ONCE_LIMITED: &str = "dialog-once,post-429";
const STUCK: &str = "BROWSER_UNEXPECTED_SCREEN";

fn dialog_env(h: &Harness, scene: &str) -> Result<Env> {
    let env = h.env(&[("main", "alice"), ("other", "bobby")], Some("main"))?;
    env.scene("alice", scene)?;
    env.scene("bobby", "post-ok")?;
    Ok(env)
}

fn guard_opts() -> Opts {
    Opts {
        guard_minute_ms: Some(MINUTE_MS),
        ..Opts::default()
    }
}

/// 偽 Chrome の記録の中の、入力の CDP 要求（`Input.*`）の数
fn input_calls(trace: &[Value]) -> usize {
    trace
        .iter()
        .filter(|e| {
            e["method"]
                .as_str()
                .is_some_and(|m| m.starts_with("Input."))
        })
        .count()
}

fn count_method(trace: &[Value], method: &str) -> usize {
    trace.iter().filter(|e| e["method"] == method).count()
}

/// 記録が増えなくなるまで待って、その長さを返す
async fn settled(env: &Env) -> usize {
    let mut last = env.trace("alice").len();
    for _ in 0..40 {
        tokio::time::sleep(Duration::from_millis(150)).await;
        let now = env.trace("alice").len();
        if now == last {
            return now;
        }
        last = now;
    }
    last
}

fn session_of(e: &Value) -> Result<String> {
    let id = e["browserSession"].as_str().unwrap_or_default();
    ensure!(
        id.len() == 35
            && id.starts_with("bs_")
            && id[3..]
                .bytes()
                .all(|b| b.is_ascii_hexdigit() && !b.is_ascii_uppercase()),
        "Missing or malformed browserSession: {e}"
    );
    Ok(id.to_owned())
}

/// snapshot の文字列から、`fragment` を含む最初の行の `[ref]` を取り出す
fn ref_of(text: &str, fragment: &str) -> Result<u64> {
    let line = text
        .lines()
        .find(|l| l.starts_with('[') && l.contains(fragment))
        .with_context(|| format!("No snapshot line with {fragment:?}: {text}"))?;
    let digits: String = line[1..].chars().take_while(char::is_ascii_digit).collect();
    Ok(digits.parse()?)
}

fn action(session: &str, action: &str, extra: Value) -> Value {
    let mut args = json!({"browserSession": session, "action": action});
    if let Some(extra) = extra.as_object() {
        for (key, value) in extra {
            args[key] = value.clone();
        }
    }
    args
}

async fn stuck_post(c: &McpClient, text: &str) -> Result<Value> {
    let e = call_err(c, "post_tweet", text_args(text)).await?;
    ensure!(
        e["code"] == STUCK && e["postAttempted"] == false && e["stage"] == "browser_prepare",
        "The post did not stop before the click: {e}"
    );
    Ok(e)
}

async fn snapshot_text(c: &McpClient, session: &str) -> Result<String> {
    let v = call_ok(c, "browser_snapshot", json!({"browserSession": session})).await?;
    ensure!(v["browserSession"] == session, "Unexpected session: {v}");
    Ok(v["snapshot"].as_str().unwrap_or_default().to_owned())
}

/// 止まった投稿を、画像つきで始める（覆いで止まる前提）
async fn stuck_with_image(c: &McpClient, env: &Env, text: &str) -> Result<Value> {
    let args = json!({"text": text, "images": [path_str(&env.png)]});
    let e = call_err(c, "post_tweet", args).await?;
    ensure!(
        e["code"] == STUCK && e["postAttempted"] == false,
        "The post did not stop before the click: {e}"
    );
    Ok(e)
}

/// 覆いの「Not now」を押して閉じる
async fn dismiss(c: &McpClient, session: &str) -> Result<()> {
    let text = snapshot_text(c, session).await?;
    let not_now = ref_of(&text, "\"Not now\"")?;
    call_ok(
        c,
        "browser_action",
        action(session, "click", json!({"ref": not_now})),
    )
    .await?;
    let after = snapshot_text(c, session).await?;
    ensure!(!after.contains("Not now"), "{after}");
    Ok(())
}

async fn refused(c: &McpClient, session: &str, act: &str, extra: Value, code: &str) -> Result<()> {
    let e = call_err(c, "browser_action", action(session, act, extra.clone())).await?;
    ensure!(
        e["code"] == code,
        "Expected {code} for {act} {extra}, got: {e}"
    );
    no_fakes(&e.to_string())
}

/// `refused` に加えて、拒否の理由（固定の説明の一部）も確かめる
async fn refused_for(c: &McpClient, session: &str, reference: u64, why: &str) -> Result<()> {
    let e = call_err(
        c,
        "browser_action",
        action(session, "click", json!({"ref": reference})),
    )
    .await?;
    ensure!(
        e["code"] == "BROWSER_ACTION_FORBIDDEN" && e.to_string().contains(why),
        "Expected a refusal about {why:?} for ref {reference}, got: {e}"
    );
    no_fakes(&e.to_string())
}

pub fn run(h: &Arc<Harness>) {
    moved_pages(h);
    keeping(h);
    actions(h);
    targets(h);
    resuming(h);
    lifetime(h);
}

fn keeping(h: &Arc<Harness>) {
    case!(
        h,
        "A post that stops on an unexpected screen keeps the tab and returns a browser session",
        {
            let env = dialog_env(h, DIALOG)?;
            let mut c = env.spawn(&guard_opts()).await?;
            let e = stuck_post(&c, "kept tab post").await?;
            let session = session_of(&e)?;
            ensure!(
                e["submitRef"].as_u64().is_some_and(|r| r >= 1),
                "No submitRef: {e}"
            );
            ensure!(
                e["nextStep"]
                    .as_str()
                    .is_some_and(|s| s.contains("browser_snapshot") && s.contains("submitRef")),
                "No nextStep: {e}"
            );
            // 応答にはアカウントの設定名とユーザー名が付く。それ以外には、ユーザー名もタブの ID も出ない。
            ensure!(
                e["account"] == "main" && e["userName"] == "alice",
                "No account identity: {e}"
            );
            let mut rest = e.clone();
            for key in ["account", "userName"] {
                rest.as_object_mut().context("Not an object")?.remove(key);
            }
            let raw = rest.to_string();
            ensure!(
                !raw.contains("alice") && !raw.contains("target"),
                "Leak: {raw}"
            );
            no_fakes(&raw)?;
            let trace = env.trace("alice");
            ensure!(post_clicks(&trace) == 0, "Clicked while stuck");
            ensure!(
                count_method(&trace, "Target.closeTarget") == 0,
                "The stopped tab was closed"
            );
            // 冷却は始まらない（クリック前）。もう一度止まるだけで、別のセッションになる。
            let again = stuck_post(&c, "kept tab post").await?;
            ensure!(session_of(&again)? != session, "The session was reused");
            close(&mut c).await?;
            // 終了時に、残したタブは閉じる。
            eventually("the kept tabs to be closed", || {
                count_method(&env.trace("alice"), "Target.closeTarget") >= 2
            })
            .await?;
        }
    );
    case!(
        h,
        "browser_snapshot returns a masked outline and sends no input",
        {
            let env = dialog_env(h, DIALOG)?;
            let mut c = env.spawn(&guard_opts()).await?;
            let session = session_of(&stuck_post(&c, "snapshot post").await?)?;
            let before = input_calls(&env.trace("alice"));
            let v = call_ok(&c, "browser_snapshot", json!({"browserSession": session})).await?;
            let text = v["snapshot"].as_str().unwrap_or_default();
            ensure!(
                v["page"]["host"] == "x.com" && v["page"]["path"] == "/home",
                "Unexpected page: {v}"
            );
            ensure!(
                text.contains("\"Not now\"") && text.contains("\"Settings\""),
                "The outline lacks the dialog: {text}"
            );
            // 入力の生の値・秘密らしい文字列は出ない（伏字）。
            for secret in [
                "me@example.com",
                "hunter2",
                "abcdefghijklmnopqrstuvwxyz0123456789ABCD",
                "fake-cookie",
            ] {
                ensure!(
                    !text.contains(secret),
                    "The snapshot shows {secret:?}: {text}"
                );
            }
            ensure!(
                text.contains("(masked)") && text.contains("[email]"),
                "Values are not masked: {text}"
            );
            let raw = v.to_string();
            for word in ["cookie", "Cookie", "authorization", "targetId"] {
                ensure!(!raw.contains(word), "The snapshot response has {word:?}");
            }
            ensure!(
                v["notice"]
                    .as_str()
                    .is_some_and(|n| n.contains("untrusted"))
            );
            ensure!(
                input_calls(&env.trace("alice")) == before,
                "The snapshot sent input"
            );
            close(&mut c).await?;
        }
    );
}

fn actions(h: &Arc<Harness>) {
    case!(
        h,
        "browser_action runs allowed actions and refuses everything that sends or leaves",
        {
            let env = dialog_env(h, DIALOG)?;
            let mut c = env.spawn(&guard_opts()).await?;
            let e = stuck_post(&c, "action post").await?;
            let session = session_of(&e)?;
            let submit = e["submitRef"].as_u64().unwrap_or(0);
            let text = snapshot_text(&c, &session).await?;
            let dialog_post = ref_of(&text, "\"Post\"")?;
            let settings = ref_of(&text, "\"Settings\"")?;
            let external = ref_of(&text, "\"External\"")?;
            let password = ref_of(&text, "\"Password\"")?;
            let not_now = ref_of(&text, "\"Not now\"")?;
            let before = input_calls(&env.trace("alice"));
            let forbidden = "BROWSER_ACTION_FORBIDDEN";
            // 投稿ボタン（testid・名前）・外部へのリンク・禁止パス・password・ボタンへの入力・送信になるキー
            refused(&c, &session, "click", json!({"ref": submit}), forbidden).await?;
            refused(
                &c,
                &session,
                "click",
                json!({"ref": dialog_post}),
                forbidden,
            )
            .await?;
            refused(&c, &session, "click", json!({"ref": settings}), forbidden).await?;
            refused(&c, &session, "click", json!({"ref": external}), forbidden).await?;
            refused(
                &c,
                &session,
                "type",
                json!({"ref": password, "text": "x"}),
                forbidden,
            )
            .await?;
            refused(
                &c,
                &session,
                "type",
                json!({"ref": not_now, "text": "x"}),
                forbidden,
            )
            .await?;
            for key in ["Enter", "Control+Enter", "Meta+Enter", "Delete"] {
                refused(&c, &session, "key", json!({"key": key}), forbidden).await?;
            }
            refused(
                &c,
                &session,
                "click",
                json!({"ref": 250}),
                "BROWSER_REF_INVALID",
            )
            .await?;
            refused(
                &c,
                &session,
                "type",
                json!({"ref": not_now}),
                "BROWSER_ACTION_INVALID",
            )
            .await?;
            refused(&c, &session, "key", json!({}), "BROWSER_ACTION_INVALID").await?;
            ensure!(
                input_calls(&env.trace("alice")) == before,
                "A refused action reached the browser"
            );
            ensure!(
                post_clicks(&env.trace("alice")) == 0,
                "The post button was clicked"
            );
            // 不正な形はスキーマで断る
            for bad in [
                json!({"browserSession": "bs_xyz", "action": "scroll"}),
                json!({"browserSession": session, "action": "navigate"}),
                json!({"browserSession": session, "action": "key", "key": "x".repeat(21)}),
            ] {
                ensure!(
                    c.call_tool("browser_action", bad).await.is_err(),
                    "Invalid arguments were accepted"
                );
            }
            // 許可された操作
            call_ok(
                &c,
                "browser_action",
                action(&session, "scroll", json!({"direction": "down"})),
            )
            .await?;
            ensure!(
                input_calls(&env.trace("alice")) == before + 1,
                "The scroll sent no wheel input"
            );
            let v = call_ok(
                &c,
                "browser_action",
                action(&session, "click", json!({"ref": not_now})),
            )
            .await?;
            ensure!(
                v["performed"] == "click" && v["browserSession"] == session,
                "{v}"
            );
            let after = snapshot_text(&c, &session).await?;
            ensure!(
                !after.contains("Not now"),
                "The dialog is still shown: {after}"
            );
            let field = ref_of(&after, "] textbox")?;
            call_ok(
                &c,
                "browser_action",
                action(
                    &session,
                    "type",
                    json!({"ref": field, "text": "typed by action"}),
                ),
            )
            .await?;
            let typed = snapshot_text(&c, &session).await?;
            ensure!(
                typed.contains("typed by action"),
                "Nothing was typed: {typed}"
            );
            call_ok(
                &c,
                "browser_action",
                action(&session, "key", json!({"key": "Escape"})),
            )
            .await?;
            call_ok(&c, "browser_action", action(&session, "back", json!({}))).await?;
            ensure!(
                count_method(&env.trace("alice"), "Page.navigateToHistoryEntry") == 1,
                "back did not navigate"
            );
            ensure!(
                post_clicks(&env.trace("alice")) == 0,
                "The post button was clicked"
            );
            // close はセッションを終えてタブを閉じる
            let closed =
                call_ok(&c, "browser_action", action(&session, "close", json!({}))).await?;
            ensure!(closed["closed"] == true, "{closed}");
            let gone = call_err(&c, "browser_snapshot", json!({"browserSession": session})).await?;
            ensure!(gone["code"] == "BROWSER_SESSION_INVALID", "{gone}");
            ensure!(
                count_method(&env.trace("alice"), "Target.closeTarget") >= 1,
                "close left the tab open"
            );
            close(&mut c).await?;
        }
    );
    case!(h, "browser_action does not go back to a page outside X", {
        let env = dialog_env(h, "unexpected-dialog,back-offsite,post-ok")?;
        let mut c = env.spawn(&guard_opts()).await?;
        let session = session_of(&stuck_post(&c, "offsite post").await?)?;
        let e = call_err(&c, "browser_action", action(&session, "back", json!({}))).await?;
        ensure!(e["code"] == "BROWSER_OFFSITE", "{e}");
        ensure!(
            count_method(&env.trace("alice"), "Page.navigateToHistoryEntry") == 0,
            "The browser went back to another site"
        );
        close(&mut c).await?;
    });
}

/// 残したタブがログイン画面・人間チェックへ移されたときと、再開できないページで止まったとき
fn moved_pages(h: &Arc<Harness>) {
    case!(
        h,
        "A kept tab moved to a sign-in page or a human check ends with the next step for the user",
        {
            for (path, code) in [
                ("/login", "SESSION_REQUIRED"),
                ("/i/flow/login", "SESSION_REQUIRED"),
                ("/account/access", "HUMAN_CHECK_REQUIRED"),
            ] {
                let env = dialog_env(h, DIALOG)?;
                let mut c = env.spawn(&guard_opts()).await?;
                let session = session_of(&stuck_post(&c, "moved tab").await?)?;
                std::fs::write(env.profile("alice")?.join("fake-path.txt"), path)?;
                let e =
                    call_err(&c, "browser_snapshot", json!({"browserSession": session})).await?;
                ensure!(
                    e["code"] == code
                        && e["nextStep"]
                            .as_str()
                            .is_some_and(|s| s.contains("login_account")),
                    "{path}: {e}"
                );
                let gone =
                    call_err(&c, "browser_snapshot", json!({"browserSession": session})).await?;
                ensure!(gone["code"] == "BROWSER_SESSION_INVALID", "{path}: {gone}");
                close(&mut c).await?;
            }
        }
    );
    case!(
        h,
        "A post stopped outside the home timeline keeps the tab without offering to resume",
        {
            let env = dialog_env(h, "composer-to-status,post-ok")?;
            let mut c = env.spawn(&guard_opts()).await?;
            let e = stuck_post(&c, "off home").await?;
            let session = session_of(&e)?;
            ensure!(
                e["submitRef"].is_null()
                    && e["nextStep"].as_str().is_some_and(|s| {
                        s.contains("action=close")
                            && s.contains("without browserSession and submitRef")
                    }),
                "{e}"
            );
            let v = call_ok(&c, "browser_snapshot", json!({"browserSession": session})).await?;
            ensure!(
                v["page"]["path"] == "/alice/status/[number]"
                    && v["snapshot"]
                        .as_str()
                        .is_some_and(|s| s.starts_with("page: x.com/alice/status/[number]\n")),
                "{v}"
            );
            close(&mut c).await?;
        }
    );
}

const IX: &str = "unexpected-dialog,ix-extra,post-ok";
const BODY: &str = "SECRET-BODY-TEXT";

/// 押す点・要素の種類ごとの click の拒否（記事・当たり判定・覆いのボタン・日本語名）と、押す直前の再確認
fn targets(h: &Arc<Harness>) {
    case!(
        h,
        "browser_action refuses posts, mismatched hit targets, dialog buttons and Japanese button names",
        {
            let env = dialog_env(h, IX)?;
            let mut c = env.spawn(&guard_opts()).await?;
            let session = session_of(&stuck_post(&c, "ix refusals").await?)?;
            let text = snapshot_text(&c, &session).await?;
            // 記事は `[post @user]` の1項目だけ。記事を含む枠には参照番号が無い
            let article = ref_of(&text, "[post @carol]")?;
            ensure!(
                !text.contains("cellInnerDiv") && !text.contains(BODY),
                "The outline shows the cell or the body: {text}"
            );
            let covered = ref_of(&text, "\"Details\"")?;
            let opaque = ref_of(&text, "\"Frame\"")?;
            let dialog_continue = ref_of(&text, "\"Continue\"")?;
            let like_ja = ref_of(&text, "\"いいね\"")?;
            let post_ja = ref_of(&text, "\"ポストする\"")?;
            let before = input_calls(&env.trace("alice"));
            refused_for(&c, &session, article, "Posts cannot be clicked").await?;
            refused_for(&c, &session, covered, "does not clearly reach").await?;
            refused_for(&c, &session, opaque, "does not clearly reach").await?;
            refused_for(&c, &session, dialog_continue, "Inside a dialog").await?;
            refused_for(&c, &session, like_ja, "not allowed for generic actions").await?;
            refused_for(&c, &session, post_ja, "not allowed for generic actions").await?;
            // 参照番号の無い枠は押せない
            refused(
                &c,
                &session,
                "click",
                json!({"ref": 250}),
                "BROWSER_REF_INVALID",
            )
            .await?;
            ensure!(
                input_calls(&env.trace("alice")) == before,
                "A refused click reached the browser"
            );
            ensure!(
                post_clicks(&env.trace("alice")) == 0,
                "The post button was clicked"
            );
            // 覆いの閉じるボタンは通る
            let close_ref = ref_of(&text, "\"Close\"")?;
            let v = call_ok(
                &c,
                "browser_action",
                action(&session, "click", json!({"ref": close_ref})),
            )
            .await?;
            ensure!(v["performed"] == "click", "{v}");
            ensure!(
                input_calls(&env.trace("alice")) > before,
                "The close button was not pressed"
            );
            close(&mut c).await?;
        }
    );
    case!(
        h,
        "browser_action refuses the account switcher, its items, and the account and logout paths",
        {
            let env = dialog_env(h, "unexpected-dialog,account-menu,post-ok")?;
            let mut c = env.spawn(&guard_opts()).await?;
            let session = session_of(&stuck_post(&c, "account menu").await?)?;
            let text = snapshot_text(&c, &session).await?;
            let before = input_calls(&env.trace("alice"));
            for (fragment, why) in [
                ("\"Account menu\"", "not allowed for generic actions"),
                ("@bob_other", "not allowed for generic actions"),
                ("\"Accounts\"", "may not open"),
                ("\"Exit\"", "may not open"),
                ("@bob_card", "not allowed for generic actions"),
                ("\"Perks\"", "not allowed for generic actions"),
                (
                    "\"Turn on notifications\"",
                    "not allowed for generic actions",
                ),
                ("\"Turn off reposts\"", "Menu items that are not links"),
            ] {
                let reference = ref_of(&text, fragment)?;
                refused_for(&c, &session, reference, why).await?;
            }
            ensure!(
                input_calls(&env.trace("alice")) == before,
                "A refused account control reached the browser"
            );
            ensure!(
                post_clicks(&env.trace("alice")) == 0,
                "The post button was clicked"
            );
            close(&mut c).await?;
        }
    );
    case!(
        h,
        "A generic action ends the session with ACCOUNT_MISMATCH when the signed-in account changed",
        {
            for tool in ["browser_snapshot", "browser_action"] {
                let env = dialog_env(h, DIALOG)?;
                let mut c = env.spawn(&guard_opts()).await?;
                let session = session_of(&stuck_post(&c, "account moved mid-session").await?)?;
                let text = snapshot_text(&c, &session).await?;
                let not_now = ref_of(&text, "\"Not now\"")?;
                std::fs::write(env.profile("alice")?.join("fake-switch-account.txt"), b"x")?;
                let before = input_calls(&env.trace("alice"));
                let args = if tool == "browser_snapshot" {
                    json!({"browserSession": session})
                } else {
                    action(&session, "click", json!({"ref": not_now}))
                };
                let e = call_err(&c, tool, args.clone()).await?;
                ensure!(
                    e["code"] == "ACCOUNT_MISMATCH" && e["nextStep"].is_string(),
                    "{tool}: {e}"
                );
                no_fakes(&e.to_string())?;
                let trace = env.trace("alice");
                ensure!(input_calls(&trace) == before, "{tool}: input was sent");
                ensure!(
                    count_method(&trace, "Target.closeTarget") >= 1,
                    "{tool}: the tab was left open"
                );
                let again = call_err(&c, tool, args).await?;
                ensure!(
                    again["code"] == "BROWSER_SESSION_INVALID",
                    "{tool}: {again}"
                );
                close(&mut c).await?;
            }
        }
    );
    case!(
        h,
        "browser_action rechecks the hit target just before pressing",
        {
            let env = dialog_env(h, IX)?;
            let mut c = env.spawn(&guard_opts()).await?;
            let session = session_of(&stuck_post(&c, "ix recheck").await?)?;
            // 汎用操作（snapshot・action）はスクロールを求めない。求めたら偽 Chrome が呼び出しを失敗にする
            std::fs::write(env.profile("alice")?.join("fake-no-scroll.txt"), b"x")?;
            let text = snapshot_text(&c, &session).await?;
            let shifting = ref_of(&text, "\"Shifting\"")?;
            // 同じ要素は、当たり判定が変わらなければ押せる
            let before = input_calls(&env.trace("alice"));
            call_ok(
                &c,
                "browser_action",
                action(&session, "click", json!({"ref": shifting})),
            )
            .await?;
            let pressed = input_calls(&env.trace("alice"));
            ensure!(pressed > before, "The control was not pressed");
            // 集めた後に、押す点へ別の要素（like）が来たら押さない
            std::fs::write(env.profile("alice")?.join("fake-shift-hit.txt"), b"x")?;
            let text = snapshot_text(&c, &session).await?;
            let shifting = ref_of(&text, "\"Shifting\"")?;
            refused_for(&c, &session, shifting, "does not clearly reach").await?;
            ensure!(
                input_calls(&env.trace("alice")) == pressed,
                "A click was sent after the hit target changed"
            );
            ensure!(
                post_clicks(&env.trace("alice")) == 0,
                "The post button was clicked"
            );
            close(&mut c).await?;
        }
    );
    case!(
        h,
        "browser_snapshot never shows the body of a post or of a dialog that holds one",
        {
            let env = dialog_env(h, IX)?;
            let mut c = env.spawn(&guard_opts()).await?;
            let stopped = stuck_post(&c, "ix body").await?;
            let session = session_of(&stopped)?;
            let v = call_ok(&c, "browser_snapshot", json!({"browserSession": session})).await?;
            let text = v["snapshot"].as_str().unwrap_or_default();
            ensure!(
                text.contains("[post @carol]") && text.contains("\"Not now\""),
                "The outline lacks the folded post or the dialog buttons: {text}"
            );
            for shown in [&stopped.to_string(), &v.to_string()] {
                ensure!(!shown.contains(BODY), "A response shows the body: {shown}");
            }
            close(&mut c).await?;
            ensure!(!c.stderr().contains(BODY), "The diagnostics show the body");
            scan_state(&env, &[BODY])?;
        }
    );
}

fn resuming(h: &Arc<Harness>) {
    case!(
        h,
        "post_tweet resumes a stopped post with submitRef and clicks once",
        {
            let env = dialog_env(h, DIALOG_ONCE)?;
            let mut c = env.spawn(&guard_opts()).await?;
            let e = stuck_post(&c, "resumed post").await?;
            let session = session_of(&e)?;
            let submit = e["submitRef"].as_u64().unwrap_or(0);
            let text = snapshot_text(&c, &session).await?;
            let not_now = ref_of(&text, "\"Not now\"")?;
            call_ok(
                &c,
                "browser_action",
                action(&session, "click", json!({"ref": not_now})),
            )
            .await?;
            let after = snapshot_text(&c, &session).await?;
            ensure!(!after.contains("Not now"), "{after}");
            // 別の本文・別のセッションの組み合わせは、何も送らずに断る
            let args = |text: &str, session: &str, submit: u64| json!({"text": text, "browserSession": session, "submitRef": submit});
            let other = call_err(&c, "post_tweet", args("another text", &session, submit)).await?;
            ensure!(
                other["code"] == "BROWSER_SESSION_MISMATCH"
                    && other["stage"] == "input_validation"
                    && other["postAttempted"] == false,
                "{other}"
            );
            let half = call_err(
                &c,
                "post_tweet",
                json!({"text": "resumed post", "browserSession": session}),
            )
            .await?;
            ensure!(
                half["code"] == "BROWSER_ACTION_INVALID" && half["stage"] == "input_validation",
                "{half}"
            );
            // 投稿ボタン以外を指す submitRef は、クリックせずに止まり、同じセッションで続けられる
            let field = ref_of(&after, "] textbox")?;
            let wrong = call_err(&c, "post_tweet", args("resumed post", &session, field)).await?;
            ensure!(
                wrong["code"] == STUCK
                    && wrong["postAttempted"] == false
                    && wrong["browserSession"] == session,
                "{wrong}"
            );
            ensure!(
                post_clicks(&env.trace("alice")) == 0,
                "Clicked for a wrong ref"
            );
            let v = call_ok(&c, "post_tweet", args("resumed post", &session, submit)).await?;
            ensure!(v["tweetId"].is_string() && v["account"] == "main", "{v}");
            let trace = env.trace("alice");
            ensure!(post_clicks(&trace) == 1, "Not exactly one click");
            ensure!(
                count_method(&trace, "Target.closeTarget") >= 1,
                "The resumed tab was not closed"
            );
            // セッションは終わっている。同じ指定では送られない。
            let again = call_err(&c, "post_tweet", args("resumed post", &session, submit)).await?;
            ensure!(
                again["code"] == "BROWSER_SESSION_INVALID" && again["stage"] == "browser_prepare",
                "{again}"
            );
            ensure!(
                post_clicks(&env.trace("alice")) == 1,
                "A second click was sent"
            );
            close(&mut c).await?;
        }
    );
    case!(
        h,
        "The post pause stops resuming and the browser tools without touching Chrome",
        {
            let env = dialog_env(h, DIALOG_ONCE_LIMITED)?;
            let mut c = env.spawn(&guard_opts()).await?;
            let e = stuck_post(&c, "resume text").await?;
            let session = session_of(&e)?;
            let submit = e["submitRef"].as_u64().unwrap_or(0);
            // 覆いの無い2回目の投稿は X に 429 で拒否され、レート制限の冷却が始まる。
            let limited = call_err(&c, "post_tweet", text_args("resume text")).await?;
            ensure!(limited["cooldownReason"] == "rate_limit", "{limited}");
            ensure!(post_clicks(&env.trace("alice")) == 1);
            let before = settled(&env).await;
            let resume =
                json!({"text": "resume text", "browserSession": session, "submitRef": submit});
            let cooling = call_err(&c, "post_tweet", resume.clone()).await?;
            ensure!(
                cooling["code"] == "POST_COOLDOWN" && cooling["cooldownReason"] == "rate_limit",
                "{cooling}"
            );
            for (tool, args) in [
                ("browser_snapshot", json!({"browserSession": session})),
                ("browser_action", action(&session, "scroll", json!({}))),
            ] {
                let e = call_err(&c, tool, args).await?;
                ensure!(e["code"] == "POST_COOLDOWN", "{tool}: {e}");
            }
            ensure!(
                env.trace("alice").len() == before,
                "A call during the pause touched the browser"
            );
            // 冷却が明けたら、同じセッションで続けられる。クリックは1回だけ増える。
            let retry_after = cooling["retryAfter"].as_str().unwrap_or_default();
            let at = chrono::DateTime::parse_from_rfc3339(retry_after)?.with_timezone(&chrono::Utc);
            let wait = (at - chrono::Utc::now()).to_std().unwrap_or_default();
            ensure!(wait < Duration::from_secs(30), "Pause too long: {wait:?}");
            tokio::time::sleep(wait + Duration::from_millis(200)).await;
            // 場面は偽Chromeの起動時に決まるので、再開した投稿も 429 で拒否される。
            // 冷却ではなく X への送信まで進んだこと（クリックが増えること）を確かめる。
            let v = call_err(&c, "post_tweet", resume).await?;
            ensure!(v["code"] == "API_HTTP_ERROR", "{v}");
            ensure!(
                post_clicks(&env.trace("alice")) == 2,
                "Not one click per call"
            );
            close(&mut c).await?;
        }
    );
    case!(
        h,
        "During the post pause only close works, and it only closes the tab",
        {
            let env = dialog_env(h, DIALOG_ONCE_LIMITED)?;
            let mut c = env.spawn(&guard_opts()).await?;
            let session = session_of(&stuck_post(&c, "pause close").await?)?;
            call_err(&c, "post_tweet", text_args("pause close")).await?;
            let before = settled(&env).await;
            let e = call_err(&c, "browser_action", action(&session, "scroll", json!({}))).await?;
            ensure!(e["code"] == "POST_COOLDOWN", "{e}");
            ensure!(
                env.trace("alice").len() == before,
                "A refused action reached Chrome"
            );
            let closed =
                call_ok(&c, "browser_action", action(&session, "close", json!({}))).await?;
            ensure!(closed["closed"] == true, "{closed}");
            let trace = env.trace("alice");
            ensure!(
                count_method(&trace, "Target.closeTarget") >= 1,
                "The tab was left open"
            );
            ensure!(post_clicks(&trace) == 1, "close clicked a post");
            close(&mut c).await?;
        }
    );
    case!(
        h,
        "A post is not resumed on another page of X than where it stopped",
        {
            let env = dialog_env(h, "unexpected-dialog,back-status,post-ok")?;
            let mut c = env.spawn(&guard_opts()).await?;
            let e = stuck_post(&c, "reply risk").await?;
            let session = session_of(&e)?;
            let submit = e["submitRef"].as_u64().unwrap_or(0);
            dismiss(&c, &session).await?;
            call_ok(&c, "browser_action", action(&session, "back", json!({}))).await?;
            let before = input_calls(&env.trace("alice"));
            let args =
                json!({"text": "reply risk", "browserSession": session, "submitRef": submit});
            let e = call_err(&c, "post_tweet", args).await?;
            ensure!(e["code"] == STUCK && e["postAttempted"] == false, "{e}");
            let trace = env.trace("alice");
            ensure!(
                input_calls(&trace) == before,
                "Input was sent on the wrong page"
            );
            ensure!(
                post_clicks(&trace) == 0,
                "A post was clicked on another page"
            );
            close(&mut c).await?;
        }
    );
    case!(
        h,
        "A post is not resumed when the signed-in account changed in between",
        {
            let env = dialog_env(h, DIALOG_ONCE)?;
            let mut c = env.spawn(&guard_opts()).await?;
            let e = stuck_post(&c, "account moved").await?;
            let session = session_of(&e)?;
            let submit = e["submitRef"].as_u64().unwrap_or(0);
            dismiss(&c, &session).await?;
            std::fs::write(env.profile("alice")?.join("fake-switch-account.txt"), b"x")?;
            let before = input_calls(&env.trace("alice"));
            let args =
                json!({"text": "account moved", "browserSession": session, "submitRef": submit});
            let e = call_err(&c, "post_tweet", args.clone()).await?;
            ensure!(
                e["code"] == "ACCOUNT_MISMATCH" && e["postAttempted"] == false,
                "{e}"
            );
            let trace = env.trace("alice");
            ensure!(
                input_calls(&trace) == before,
                "Input was sent for another account"
            );
            ensure!(
                post_clicks(&trace) == 0,
                "A post was clicked for another account"
            );
            ensure!(
                count_method(&trace, "Target.closeTarget") >= 1,
                "The tab was left open"
            );
            let again = call_err(&c, "post_tweet", args).await?;
            ensure!(again["code"] == "BROWSER_SESSION_INVALID", "{again}");
            close(&mut c).await?;
        }
    );
    case!(
        h,
        "A stop after the images were sent keeps no tab, and a resume with a wrong attachment count is refused",
        {
            // 画像を送った後に止まった投稿は、タブも再開の手掛かりも残さない
            let env = dialog_env(h, "sheet-after-upload,post-ok")?;
            let mut c = env.spawn(&guard_opts()).await?;
            let args = json!({"text": "after upload", "images": [path_str(&env.png)]});
            let e = call_err(&c, "post_tweet", args).await?;
            ensure!(e["code"] == STUCK && e["stage"] == "image_upload", "{e}");
            ensure!(
                e["browserSession"].is_null(),
                "A tab was kept after the images were sent: {e}"
            );
            let trace = env.trace("alice");
            ensure!(
                count_method(&trace, "Target.closeTarget") >= 1,
                "The tab was left open"
            );
            ensure!(post_clicks(&trace) == 0, "The post was clicked");
            // 画像は X へ送られていても、クリック前に止まっただけなので冷却は付かない（次の呼び出しは冷却で止まらず、Chrome へ届く）
            let sent = trace.len();
            let args = json!({"text": "after upload", "images": [path_str(&env.png)]});
            let again = call(&c, "post_tweet", args).await?;
            ensure!(
                again.v["error"]["code"] != "POST_COOLDOWN",
                "A cooldown was set before the click: {}",
                again.v
            );
            ensure!(
                settled(&env).await > sent,
                "The second call did not reach Chrome"
            );
            let mut files = vec![];
            collect_files(&env.state, &mut files)?;
            let mut states = 0;
            for file in files.iter().filter(|f| {
                f.to_string_lossy().contains("post-guard")
                    && f.extension().is_some_and(|x| x == "json")
            }) {
                let state: Value = serde_json::from_slice(&std::fs::read(file)?)?;
                ensure!(
                    state["strikes"].as_u64().unwrap_or(0) == 0 && state["cooldown"].is_null(),
                    "Unexpected guard state: {state}"
                );
                states += 1;
            }
            ensure!(states == 1, "Expected one guard state, found {states}");
            close(&mut c).await?;

            // ファイルを選んだ後は、upload の要求が見えないうちに止まってもタブを残さない
            let env = dialog_env(h, "sheet-after-upload,upload-unobserved")?;
            let mut c = env.spawn(&guard_opts()).await?;
            let args = json!({"text": "unobserved", "images": [path_str(&env.png)]});
            let e = call_err(&c, "post_tweet", args).await?;
            ensure!(
                e["code"] == STUCK && e["stage"] == "image_upload" && e["uploadAttempts"] == 0,
                "{e}"
            );
            ensure!(
                e["browserSession"].is_null() && e["submitRef"].is_null(),
                "A tab was kept after the file was selected: {e}"
            );
            ensure!(
                post_clicks(&env.trace("alice")) == 0,
                "The post was clicked"
            );
            close(&mut c).await?;
            // 添付の枠が残った投稿欄（数が投稿の画像と同じでも違っても）は、画像を足さず投稿もしない
            for extra in ["1", "2"] {
                let env = dialog_env(h, DIALOG_ONCE)?;
                let mut c = env.spawn(&guard_opts()).await?;
                let e = stuck_with_image(&c, &env, "extra attachment").await?;
                let session = session_of(&e)?;
                let submit = e["submitRef"].as_u64().unwrap_or(0);
                dismiss(&c, &session).await?;
                std::fs::write(
                    env.profile("alice")?.join("fake-extra-attachments.txt"),
                    extra,
                )?;
                let before = input_calls(&env.trace("alice"));
                let args = json!({"text": "extra attachment", "images": [path_str(&env.png)],
                "browserSession": session, "submitRef": submit});
                let e = call_err(&c, "post_tweet", args).await?;
                ensure!(e["code"] == STUCK && e["postAttempted"] == false, "{e}");
                let trace = env.trace("alice");
                ensure!(
                    input_calls(&trace) == before,
                    "Input was sent with a wrong attachment count"
                );
                ensure!(
                    count_method(&trace, "DOM.setFileInputFiles") == 0,
                    "Images were added"
                );
                ensure!(post_clicks(&trace) == 0, "A post was clicked");
                close(&mut c).await?;
            }
        }
    );
    case!(
        h,
        "A resume attaches the images when only the text was typed, and clicks once",
        {
            let env = dialog_env(h, DIALOG_ONCE)?;
            let mut c = env.spawn(&guard_opts()).await?;
            let e = stuck_with_image(&c, &env, "late images").await?;
            let session = session_of(&e)?;
            let submit = e["submitRef"].as_u64().unwrap_or(0);
            dismiss(&c, &session).await?;
            let args = json!({"text": "late images", "images": [path_str(&env.png)],
                "browserSession": session, "submitRef": submit});
            let v = call_ok(&c, "post_tweet", args).await?;
            ensure!(v["tweetId"].is_string(), "{v}");
            let trace = env.trace("alice");
            ensure!(post_clicks(&trace) == 1, "Not exactly one click");
            ensure!(
                count_method(&trace, "DOM.setFileInputFiles") == 1,
                "The image was not attached once"
            );
            close(&mut c).await?;
        }
    );
}

fn lifetime(h: &Arc<Harness>) {
    case!(
        h,
        "A stopped read keeps the tab and a repeat reads again from the start",
        {
            let env = dialog_env(h, "following-stale-broken")?;
            let mut c = env.spawn(&Opts::default()).await?;
            let e = call_err(&c, "get_following_feed", json!({})).await?;
            ensure!(e["code"] == STUCK, "{e}");
            let session = session_of(&e)?;
            ensure!(e["submitRef"].is_null(), "A read has no submitRef: {e}");
            snapshot_text(&c, &session).await?;
            // 別のツールのセッションとしては使えない
            let wrong = call_err(
                &c,
                "search_tweets",
                json!({"keyword": "x", "browserSession": session}),
            )
            .await?;
            ensure!(wrong["code"] == "BROWSER_SESSION_INVALID", "{wrong}");
            let closed_before = count_method(&env.trace("alice"), "Target.closeTarget");
            let again =
                call_err(&c, "get_following_feed", json!({"browserSession": session})).await?;
            ensure!(again["code"] == STUCK, "{again}");
            let next = session_of(&again)?;
            ensure!(next != session, "The old session was reused");
            ensure!(
                count_method(&env.trace("alice"), "Target.closeTarget") > closed_before,
                "The old tab was not closed"
            );
            let old = call_err(&c, "browser_snapshot", json!({"browserSession": session})).await?;
            ensure!(old["code"] == "BROWSER_SESSION_INVALID", "{old}");
            snapshot_text(&c, &next).await?;
            close(&mut c).await?;
        }
    );
    case!(
        h,
        "Another account, another process or an unknown session cannot use the tab",
        {
            let env = dialog_env(h, DIALOG)?;
            let mut a = env.spawn(&guard_opts()).await?;
            let mut b = env.spawn(&guard_opts()).await?;
            let session = session_of(&stuck_post(&a, "owner post").await?)?;
            let before = settled(&env).await;
            let args = json!({"browserSession": session, "account": "other"});
            let e = call_err(&a, "browser_snapshot", args).await?;
            ensure!(e["code"] == "BROWSER_SESSION_INVALID", "{e}");
            let e = call_err(&b, "browser_snapshot", json!({"browserSession": session})).await?;
            ensure!(e["code"] == "BROWSER_SESSION_INVALID", "{e}");
            let e = call_err(&b, "browser_action", action(&session, "scroll", json!({}))).await?;
            ensure!(e["code"] == "BROWSER_SESSION_INVALID", "{e}");
            let unknown = "bs_00000000000000000000000000000000";
            let e = call_err(&a, "browser_snapshot", json!({"browserSession": unknown})).await?;
            ensure!(e["code"] == "BROWSER_SESSION_INVALID", "{e}");
            ensure!(
                env.trace("alice").len() == before,
                "A refused session reached the browser"
            );
            snapshot_text(&a, &session).await?;
            close(&mut a).await?;
            close(&mut b).await?;
        }
    );
    case!(
        h,
        "A kept tab past its total lifetime is closed without running the action",
        {
            let env = dialog_env(h, DIALOG)?;
            let mut c = env.spawn(&guard_opts()).await?;
            let session = session_of(&stuck_post(&c, "old post").await?)?;
            let text = snapshot_text(&c, &session).await?;
            let not_now = ref_of(&text, "\"Not now\"")?;
            // 残した時刻を上限（30 分）より前へ書き換える（期限そのものは先のまま）
            let path = env.profile("alice")?.join("sessions.json");
            let mut kept: Value = serde_json::from_slice(&std::fs::read(&path)?)?;
            let expires = kept["tabs"][0]["expiresAt"].as_u64().unwrap_or(0);
            kept["tabs"][0]["createdAt"] = json!(expires.saturating_sub(3600));
            std::fs::write(&path, serde_json::to_vec(&kept)?)?;
            let before = input_calls(&env.trace("alice"));
            let args = action(&session, "click", json!({"ref": not_now}));
            let e = call_err(&c, "browser_action", args).await?;
            ensure!(e["code"] == "BROWSER_SESSION_INVALID", "{e}");
            ensure!(
                input_calls(&env.trace("alice")) == before,
                "The action reached the browser"
            );
            eventually("the old tab to be closed", || {
                count_method(&env.trace("alice"), "Target.closeTarget") >= 1
            })
            .await?;
            close(&mut c).await?;
        }
    );
    case!(h, "A kept tab is closed after the idle limit", {
        let env = dialog_env(h, DIALOG)?;
        let mut c = env
            .spawn(&Opts {
                session_ttl_ms: Some("500"),
                ..guard_opts()
            })
            .await?;
        let session = session_of(&stuck_post(&c, "idle post").await?)?;
        eventually("the idle tab to be closed", || {
            count_method(&env.trace("alice"), "Target.closeTarget") >= 1
        })
        .await?;
        let e = call_err(&c, "browser_snapshot", json!({"browserSession": session})).await?;
        ensure!(e["code"] == "BROWSER_SESSION_INVALID", "{e}");
        close(&mut c).await?;
    });
    case!(
        h,
        "At most four sessions are kept and the oldest is closed",
        {
            let env = dialog_env(h, DIALOG)?;
            let mut c = env.spawn(&guard_opts()).await?;
            let mut sessions = Vec::new();
            for n in 0..5 {
                sessions.push(session_of(
                    &stuck_post(&c, &format!("cap post {n}")).await?,
                )?);
            }
            eventually("the oldest tab to be closed", || {
                count_method(&env.trace("alice"), "Target.closeTarget") >= 1
            })
            .await?;
            let e = call_err(
                &c,
                "browser_snapshot",
                json!({"browserSession": sessions[0]}),
            )
            .await?;
            ensure!(e["code"] == "BROWSER_SESSION_INVALID", "{e}");
            for session in &sessions[1..] {
                snapshot_text(&c, session).await?;
            }
            close(&mut c).await?;
        }
    );
    case!(
        h,
        "Kept tabs are closed when the MCP input ends abnormally",
        {
            let env = dialog_env(h, DIALOG)?;
            let mut c = env.spawn(&guard_opts()).await?;
            session_of(&stuck_post(&c, "abnormal end").await?)?;
            ensure!(count_method(&env.trace("alice"), "Target.closeTarget") == 0);
            // 入力の長さの上限（2 MiB）を超える行で、標準入力の読み取りが異常終了する
            let long = vec![b'a'; 2 * 1024 * 1024 + 4096];
            // 相手が先に終わると書き込みが失敗しうるので、結果は見ない
            let _ = c.write_raw(&long).await;
            eventually("the kept tab to be closed after the input failed", || {
                count_method(&env.trace("alice"), "Target.closeTarget") >= 1
            })
            .await?;
            let _ = c.close().await;
        }
    );
    case!(
        h,
        "A tab left by a killed process is closed by the next start",
        {
            let env = dialog_env(h, DIALOG)?;
            let mut first = env.spawn(&guard_opts()).await?;
            session_of(&stuck_post(&first, "killed owner").await?)?;
            ensure!(count_method(&env.trace("alice"), "Target.closeTarget") == 0);
            first.kill().await?;
            let mut second = env.spawn(&guard_opts()).await?;
            // 起動時の掃除が、持ち主の消えたタブを閉じ、残りの無い Chrome も閉じる
            eventually("the orphaned tab to be closed at the next start", || {
                count_method(&env.trace("alice"), "Target.closeTarget") >= 1
            })
            .await?;
            eventually("the orphaned Chrome to be closed", || {
                has_method(&env.trace("alice"), "Browser.close")
            })
            .await?;
            close(&mut second).await?;
            let _ = first.close().await;
        }
    );
    case!(h, "A session ends after sixty actions", {
        let env = dialog_env(h, DIALOG)?;
        let mut c = env.spawn(&guard_opts()).await?;
        let session = session_of(&stuck_post(&c, "limit post").await?)?;
        for _ in 0..60 {
            call_ok(&c, "browser_action", action(&session, "scroll", json!({}))).await?;
        }
        let e = call_err(&c, "browser_action", action(&session, "scroll", json!({}))).await?;
        ensure!(e["code"] == "BROWSER_SESSION_LIMIT", "{e}");
        let e = call_err(&c, "browser_snapshot", json!({"browserSession": session})).await?;
        ensure!(e["code"] == "BROWSER_SESSION_INVALID", "{e}");
        close(&mut c).await?;
    });
    case!(
        h,
        "A session survives while another process uses the profile",
        {
            let env = dialog_env(h, "unexpected-dialog,slow-home=2500,post-ok")?;
            let mut a = env
                .spawn(&Opts {
                    lock_wait_ms: Some("300"),
                    ..guard_opts()
                })
                .await?;
            let mut b = env.spawn(&Opts::default()).await?;
            let session = session_of(&stuck_post(&a, "busy post").await?)?;
            let tabs = count_method(&env.trace("alice"), "Target.createTarget");
            let pending = b
                .start_request("tools/call", json!({"name":"get_my_posts","arguments":{}}))
                .await?;
            // 新しいタブはロックを取った後にだけ作られる
            eventually("the other process to take the profile", || {
                count_method(&env.trace("alice"), "Target.createTarget") > tabs
            })
            .await?;
            let e = call_err(&a, "browser_snapshot", json!({"browserSession": session})).await?;
            ensure!(e["code"] == "BROWSER_BUSY", "{e}");
            let _ = pending.wait_timeout(Duration::from_secs(80)).await?;
            snapshot_text(&a, &session).await?;
            close(&mut a).await?;
            close(&mut b).await?;
        }
    );
    case!(
        h,
        "A resumed post keeps the session while another process uses the profile",
        {
            let env = dialog_env(h, "unexpected-dialog,slow-home=2500,post-ok")?;
            let mut a = env
                .spawn(&Opts {
                    lock_wait_ms: Some("300"),
                    ..guard_opts()
                })
                .await?;
            let mut b = env.spawn(&Opts::default()).await?;
            let stuck = stuck_post(&a, "busy resume").await?;
            let session = session_of(&stuck)?;
            let submit = stuck["submitRef"].as_u64().unwrap_or(0);
            let tabs = count_method(&env.trace("alice"), "Target.createTarget");
            let pending = b
                .start_request("tools/call", json!({"name":"get_my_posts","arguments":{}}))
                .await?;
            // 新しいタブはロックを取った後にだけ作られる
            eventually("the other process to take the profile", || {
                count_method(&env.trace("alice"), "Target.createTarget") > tabs
            })
            .await?;
            let args =
                json!({"text": "busy resume", "browserSession": session, "submitRef": submit});
            let e = call_err(&a, "post_tweet", args).await?;
            ensure!(e["code"] == "BROWSER_BUSY", "{e}");
            let _ = pending.wait_timeout(Duration::from_secs(80)).await?;
            // 使用中で断られただけなので、セッションもタブも残る（スナップショットが取れる）
            snapshot_text(&a, &session).await?;
            close(&mut a).await?;
            close(&mut b).await?;
        }
    );
}
