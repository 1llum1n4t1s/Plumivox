//! 複数の X アカウントを使うときの取り違えの防止の試験（偽 Chrome）。
//! 同じユーザー名・大文字小文字だけが違う設定名の拒否、成功・失敗の応答の `account`・`userName`、
//! アカウントを省略したときの接続先、設定が書き換わった後のセッション、拒否記録のアカウントごとの区別、
//! 空の `PLUMIVOX_DEFAULT_ACCOUNT` を確かめる。
use super::browser_post_cases::{close, text_args};
use super::*;

const UNKNOWN_SESSION: &str = "bs_00000000000000000000000000000000";

/// アカウントを使うすべてのツールと、その呼び出しの引数
fn account_tools(account: Option<&str>) -> Vec<(&'static str, Value)> {
    let with = |mut args: Value| {
        if let Some(account) = account {
            args["account"] = json!(account);
        }
        args
    };
    vec![
        ("post_tweet", with(text_args("duplicate settings"))),
        ("check_session", with(json!({}))),
        ("get_my_posts", with(json!({}))),
        ("get_tweets", with(json!({"tweetIds": ["123"]}))),
        ("get_following_feed", with(json!({}))),
        ("search_tweets", with(json!({"keyword": "x"}))),
        (
            "browser_snapshot",
            with(json!({"browserSession": UNKNOWN_SESSION})),
        ),
        (
            "browser_action",
            with(json!({"browserSession": UNKNOWN_SESSION, "action": "close"})),
        ),
    ]
}

/// 設定ファイルの `x_accounts` を書き換える（呼び出しの間に設定が変わったふり）
fn rewrite_accounts(env: &Env, accounts: &[(&str, &str)], default: &str) -> Result<()> {
    let mut section = serde_json::Map::new();
    section.insert("default_account".into(), json!(default));
    for (name, user) in accounts {
        section.insert((*name).into(), json!({"user_name": user}));
    }
    std::fs::write(
        &env.secrets,
        serde_json::to_vec(&json!({"x_accounts": section}))?,
    )?;
    Ok(())
}

pub async fn run(h: &mut Harness) -> Result<()> {
    duplicates(h).await?;
    identity(h).await?;
    selection_and_records(h).await?;
    Ok(())
}

async fn duplicates(h: &mut Harness) -> Result<()> {
    case!(
        h,
        "Every account tool refuses settings that share a user name and none starts Chrome",
        {
            // 同じユーザー名（大文字小文字は区別しない）を、2つの設定名が持つ。
            let env = h.env(
                &[("main", "alice"), ("blog", "Alice"), ("solo", "carol")],
                Some("main"),
            )?;
            env.scene("alice", "post-ok")?;
            env.scene("carol", "post-ok")?;
            let mut c = env.spawn(&Opts::default()).await?;
            // 指定なし・重複していない設定名の指定・重複している設定名の指定のどれでも断る。
            for account in [None, Some("solo"), Some("main")] {
                for (tool, args) in account_tools(account) {
                    let e = call_err(&c, tool, args).await?;
                    ensure!(
                        e["code"] == "ACCOUNT_DUPLICATE"
                            && e["duplicates"]["sameUserName"] == json!([["blog", "main"]]),
                        "{tool} {account:?}: {e}"
                    );
                    // 値（ユーザー名）は出さず、どの設定名が重複しているかだけを返す。
                    ensure!(
                        !e.to_string().to_lowercase().contains("alice"),
                        "{tool}: the user name leaked: {e}"
                    );
                    ensure!(
                        e["account"] == json!(account),
                        "{tool}: the requested name was not shown: {e}"
                    );
                }
            }
            ensure!(
                env.trace("alice").is_empty() && env.trace("carol").is_empty(),
                "A refused tool reached the browser"
            );
            // 一覧は拒否せず、警告として示す。
            let list = call_ok(&c, "list_accounts", json!({})).await?;
            ensure!(
                list["accounts"].as_array().is_some_and(|a| a.len() == 3)
                    && list["warnings"][0]["code"] == "ACCOUNT_DUPLICATE"
                    && list["warnings"][0]["duplicates"]["sameUserName"]
                        == json!([["blog", "main"]]),
                "{list}"
            );
            close(&mut c).await?;
        }
    );
    case!(
        h,
        "Account names that differ only in letter case are refused, and a clean list has no warning",
        {
            let env = h.env(&[("Main", "alice"), ("main", "bobby")], Some("Main"))?;
            let mut c = env.spawn(&Opts::default()).await?;
            let e = call_err(&c, "check_session", json!({"account": "main"})).await?;
            ensure!(
                e["code"] == "ACCOUNT_DUPLICATE"
                    && e["duplicates"]["sameAccountName"] == json!([["Main", "main"]]),
                "{e}"
            );
            let list = call_ok(&c, "list_accounts", json!({})).await?;
            ensure!(
                list["warnings"][0]["duplicates"]["sameAccountName"] == json!([["Main", "main"]]),
                "{list}"
            );
            // 直せば、警告が消えて使える。
            rewrite_accounts(&env, &[("main", "alice"), ("blog", "bobby")], "main")?;
            let list = call_ok(&c, "list_accounts", json!({})).await?;
            ensure!(list.get("warnings").is_none(), "{list}");
            call_ok(&c, "check_session", json!({})).await?;
            close(&mut c).await?;
        }
    );
    Ok(())
}

async fn identity(h: &mut Harness) -> Result<()> {
    case!(
        h,
        "Successful and failed responses carry the account name and the user name",
        {
            let env = h.env(&[("main", "alice"), ("other", "bobby")], Some("main"))?;
            env.scene("bobby", "post-ok")?;
            let mut c = env.spawn(&Opts::default()).await?;
            // プロファイルの無いアカウントの失敗（選べた後の失敗）。
            let e = call_err(&c, "post_tweet", text_args("no profile yet")).await?;
            ensure!(
                e["code"] == "SESSION_REQUIRED"
                    && e["account"] == "main"
                    && e["userName"] == "alice",
                "{e}"
            );
            // 読み取りの失敗・ツールの入力の検査の失敗にも付く。
            let e = call_err(&c, "get_my_posts", json!({"account": "main"})).await?;
            ensure!(e["account"] == "main" && e["userName"] == "alice", "{e}");
            // 成功。
            let v = call_ok(&c, "check_session", json!({"account": "other"})).await?;
            ensure!(
                v["account"] == "other" && v["userName"] == "bobby" && v["userMatches"] == true,
                "{v}"
            );
            let v = call_ok(&c, "get_my_posts", json!({"account": "other"})).await?;
            ensure!(v["account"] == "other" && v["userName"] == "bobby", "{v}");
            let v = call_ok(
                &c,
                "post_tweet",
                json!({"account": "other", "text": "hello"}),
            )
            .await?;
            ensure!(
                v["account"] == "other" && v["userName"] == "bobby" && v["tweetId"].is_string(),
                "{v}"
            );
            // 選べなかった失敗は、指定した設定名だけを付ける（ユーザー名は分からない）。
            let e = call_err(&c, "check_session", json!({"account": "nope"})).await?;
            ensure!(
                e["code"] == "ACCOUNT_UNKNOWN"
                    && e["account"] == "nope"
                    && e.get("userName").is_none(),
                "{e}"
            );
            close(&mut c).await?;
        }
    );
    case!(
        h,
        "A browser session is refused and its tab closed when the setting now names another user",
        {
            let env = h.env(&[("main", "alice")], Some("main"))?;
            env.scene("alice", "unexpected-dialog,post-ok")?;
            env.scene("bobby", "post-ok")?;
            let mut c = env.spawn(&Opts::default()).await?;
            let stuck = call_err(&c, "post_tweet", text_args("stopped post")).await?;
            ensure!(stuck["code"] == "BROWSER_UNEXPECTED_SCREEN", "{stuck}");
            let session = stuck["browserSession"]
                .as_str()
                .context("No session")?
                .to_owned();
            // 止まった後に、同じ設定名のユーザー名が別のアカウントへ書き換えられる。
            rewrite_accounts(&env, &[("main", "bobby")], "main")?;
            let before = env
                .trace("alice")
                .iter()
                .filter(|e| e["method"] == "Target.closeTarget")
                .count();
            for (tool, args) in [
                ("browser_snapshot", json!({"browserSession": session})),
                (
                    "browser_action",
                    json!({"browserSession": session, "action": "scroll", "direction": "down"}),
                ),
            ] {
                let e = call_err(&c, tool, args).await?;
                ensure!(
                    e["code"] == "BROWSER_SESSION_INVALID"
                        && e["account"] == "main"
                        && e["userName"] == "bobby",
                    "{tool}: {e}"
                );
                // 最初の呼び出しでタブを閉じ、セッションは無くなる。
                eventually("the old tab to be closed", || {
                    env.trace("alice")
                        .iter()
                        .filter(|e| e["method"] == "Target.closeTarget")
                        .count()
                        > before
                })
                .await?;
            }
            ensure!(
                env.trace("alice")
                    .iter()
                    .all(|e| e["method"] != "Input.dispatchMouseEvent"),
                "Input reached the old tab"
            );
            ensure!(
                env.trace("bobby").is_empty(),
                "The other user's profile was touched"
            );
            close(&mut c).await?;
        }
    );
    case!(
        h,
        "A stopped post is not resumed after the setting names another user, and the old tab is closed",
        {
            let env = h.env(&[("main", "alice")], Some("main"))?;
            env.scene("alice", "unexpected-dialog,post-ok")?;
            env.scene("bobby", "post-ok")?;
            let mut c = env.spawn(&Opts::default()).await?;
            let stuck = call_err(&c, "post_tweet", text_args("stopped post")).await?;
            ensure!(stuck["code"] == "BROWSER_UNEXPECTED_SCREEN", "{stuck}");
            let session = stuck["browserSession"]
                .as_str()
                .context("No session")?
                .to_owned();
            let submit = stuck["submitRef"].as_u64().context("No submitRef")?;
            let count_states = || -> Result<usize> {
                let mut files = vec![];
                super::browser_post_cases::collect_files(
                    &env.state.join("post-guard"),
                    &mut files,
                )?;
                Ok(files
                    .iter()
                    .filter(|f| f.extension().is_some_and(|e| e == "json"))
                    .count())
            };
            let states_before = count_states()?;
            let closes_before = env
                .trace("alice")
                .iter()
                .filter(|e| e["method"] == "Target.closeTarget")
                .count();
            // 止まった後に、同じ設定名のユーザー名が別のアカウントへ書き換えられる。
            rewrite_accounts(&env, &[("main", "bobby")], "main")?;
            let e = call_err(
                &c,
                "post_tweet",
                json!({"text": "stopped post", "browserSession": session, "submitRef": submit}),
            )
            .await?;
            ensure!(
                e["code"] == "BROWSER_SESSION_INVALID" && e["userName"] == "bobby",
                "{e}"
            );
            eventually("the old tab to be closed", || {
                env.trace("alice")
                    .iter()
                    .filter(|e| e["method"] == "Target.closeTarget")
                    .count()
                    > closes_before
            })
            .await?;
            ensure!(
                post_clicks(&env.trace("alice")) == 0 && env.trace("bobby").is_empty(),
                "The resume clicked or touched the other profile"
            );
            ensure!(
                count_states()? == states_before,
                "A cooldown state was created for the new user name"
            );
            close(&mut c).await?;
        }
    );
    Ok(())
}

async fn selection_and_records(h: &mut Harness) -> Result<()> {
    case!(
        h,
        "Omitting the account goes to the default account's profile, naming one goes to its own",
        {
            let env = h.env(&[("main", "alice"), ("other", "bobby")], Some("other"))?;
            env.scene("alice", "post-ok")?;
            env.scene("bobby", "post-ok")?;
            let mut c = env.spawn(&Opts::default()).await?;
            let v = call_ok(&c, "post_tweet", text_args("to the default")).await?;
            ensure!(v["account"] == "other" && v["userName"] == "bobby", "{v}");
            ensure!(
                post_clicks(&env.trace("bobby")) == 1 && env.trace("alice").is_empty(),
                "The default account went to the wrong profile"
            );
            let v = call_ok(
                &c,
                "post_tweet",
                json!({"text": "to main", "account": "main"}),
            )
            .await?;
            ensure!(v["account"] == "main" && v["userName"] == "alice", "{v}");
            ensure!(
                post_clicks(&env.trace("alice")) == 1 && post_clicks(&env.trace("bobby")) == 1,
                "A named account went to the wrong profile"
            );
            close(&mut c).await?;
        }
    );
    case!(
        h,
        "A blank PLUMIVOX_DEFAULT_ACCOUNT counts as unset and the settings default applies",
        {
            let env = h.env(&[("main", "alice"), ("other", "bobby")], Some("other"))?;
            env.scene("bobby", "post-ok")?;
            for blank in ["", "   "] {
                let mut vars = env.child_env(&Opts::default())?;
                vars.push(("PLUMIVOX_DEFAULT_ACCOUNT".into(), blank.into()));
                let args = vec![
                    env.secrets.to_string_lossy().into_owned(),
                    env.state.to_string_lossy().into_owned(),
                ];
                let mut c = McpClient::spawn_with_env(&args, &vars).await?;
                let v = call_ok(&c, "check_session", json!({})).await?;
                ensure!(
                    v["account"] == "other" && v["userName"] == "bobby",
                    "{blank:?}: {v}"
                );
                close(&mut c).await?;
            }
        }
    );
    case!(
        h,
        "Rejection records tell accounts apart by the setting name and never hold a user name",
        {
            let env = h.env(&[("main", "alice"), ("blog", "bobby")], Some("main"))?;
            env.scene("alice", "post-226")?;
            env.scene("bobby", "post-226")?;
            let on = guard_cli_rejection(&env, &["on"]).await?;
            ensure!(on.0 == 0, "on failed: {on:?}");
            let mut c = env
                .spawn(&Opts {
                    guard_minute_ms: Some("1000"),
                    ..Opts::default()
                })
                .await?;
            for account in ["main", "blog"] {
                let e = call_err(
                    &c,
                    "post_tweet",
                    json!({"text": "refused", "account": account}),
                )
                .await?;
                ensure!(e["rejectionTextRecorded"] == true, "{e}");
            }
            let shown = guard_cli_rejection(&env, &["show"]).await?;
            ensure!(shown.0 == 0, "show failed: {shown:?}");
            let records: Vec<Value> = shown
                .1
                .lines()
                .filter(|line| !line.trim().is_empty())
                .map(serde_json::from_str)
                .collect::<std::result::Result<_, _>>()?;
            ensure!(records.len() == 2, "{}", shown.1);
            // 記録する account は設定名だけ。ハッシュなどの別のキーは足さない。
            let mut names: Vec<&str> = records
                .iter()
                .filter_map(|r| r["account"].as_str())
                .collect();
            names.sort_unstable();
            ensure!(names == ["blog", "main"], "{}", shown.1);
            ensure!(
                records.iter().all(|r| r.get("accountKey").is_none()),
                "{}",
                shown.1
            );
            // 偽 Chrome の拒否文面自体に "alice" が含まれるため、文面（texts）を除いて調べる。
            let lower = records
                .iter()
                .map(|r| {
                    let mut r = r.clone();
                    r.as_object_mut().map(|o| o.remove("texts"));
                    r.to_string().to_lowercase()
                })
                .collect::<String>();
            ensure!(
                !lower.contains("alice") && !lower.contains("bobby"),
                "A user name was recorded: {lower}"
            );
            // 冷却の状態は2つあり、ユーザー名もハッシュ用の別の欄も入らない（旧版が読める形のまま）。
            let mut files = vec![];
            super::browser_post_cases::collect_files(&env.state.join("post-guard"), &mut files)?;
            let states: Vec<_> = files
                .iter()
                .filter(|f| f.extension().is_some_and(|e| e == "json"))
                .collect();
            ensure!(states.len() == 2, "{states:?}");
            for file in states {
                let text = std::fs::read_to_string(file)?;
                ensure!(
                    !text.to_lowercase().contains("alice")
                        && !text.to_lowercase().contains("bobby")
                        && !text.contains("accountKey"),
                    "{text}"
                );
            }
            close(&mut c).await?;
        }
    );
    Ok(())
}

/// `plumivox --rejection-log <args>` を、隔離した状態ルートで端末なしに実行する
async fn guard_cli_rejection(env: &Env, args: &[&str]) -> Result<(i32, String, String)> {
    let mut command = tokio::process::Command::new(env!("CARGO_BIN_EXE_plumivox"));
    #[cfg(windows)]
    command.creation_flags(0x0800_0000);
    let output = command
        .arg("--rejection-log")
        .args(args)
        .env("PLUMIVOX_STATE_DIR", &env.state)
        .env("PLUMIVOX_LANGUAGE", "en")
        .stdin(std::process::Stdio::null())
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
