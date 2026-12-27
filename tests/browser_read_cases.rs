//! MCP の読み取り4ツール（`search_tweets`・`get_my_posts`・`get_following_feed`・`get_tweets`）の試験（偽 Chrome）。
//! 旧 twitterapi.io の偽 HTTP で確かめていた入力の境界・アカウント選択・cursor の検証・取り消しを、ブラウザ方式へ移したもの。
//! 偽 Chrome の場面は `tests/fake-chrome.rs` の S8 の説明を参照（既定は 3 ページ: 900-898、897-895、空）。
//! どのケースも、投稿ボタンを一度も押さず・入力も添付もせず、応答・標準エラー・状態ファイルに Cookie・要求ヘッダー・
//! X の拒否文面を出さず、冷却ガードの状態を作らないことを確かめる。
use super::browser_post_cases::{close, no_fakes, scan_state, text_args};
use super::*;

const HOME: &str = "https://x.com/home";
const ALL: [&str; 6] = ["900", "899", "898", "897", "896", "895"];

/// 偽 Chrome が受けた `Page.navigate` の URL（受けた順）
fn navigations(trace: &[Value]) -> Vec<String> {
    trace
        .iter()
        .filter(|e| e["method"] == "Page.navigate")
        .filter_map(|e| e["params"]["url"].as_str().map(str::to_owned))
        .collect()
}

fn ids(v: &Value) -> Vec<String> {
    v["tweets"]
        .as_array()
        .map(|a| {
            a.iter()
                .filter_map(|t| t["id"].as_str().map(str::to_owned))
                .collect()
        })
        .unwrap_or_default()
}

fn ids_are(v: &Value, expected: &[&str]) -> Result<()> {
    ensure!(ids(v) == expected, "Unexpected posts: {v}");
    Ok(())
}

/// 読み取りだけをした記録: 投稿ボタンを押さず、入力も添付もしていない
fn read_only(trace: &[Value]) -> Result<()> {
    ensure!(
        post_clicks(trace) == 0
            && !has_method(trace, "Input.insertText")
            && !has_method(trace, "DOM.setFileInputFiles"),
        "A read acted on the page"
    );
    Ok(())
}

/// 状態ルートに冷却ガードの状態が作られていない
fn no_guard(env: &Env) -> Result<()> {
    ensure!(
        !env.state.join("post-guard").exists(),
        "A read created the post guard state"
    );
    Ok(())
}

fn one_account(h: &Harness, scene: &str) -> Result<Env> {
    let env = h.env(&[("main", "alice")], Some("main"))?;
    env.scene("alice", scene)?;
    Ok(env)
}

fn query_of(url: &str) -> Result<String> {
    let parsed = url::Url::parse(url)?;
    parsed
        .query_pairs()
        .find(|(k, _)| k == "q")
        .map(|(_, v)| v.into_owned())
        .context("The search URL has no q")
}

fn flag(url: &str, name: &str) -> Result<Option<String>> {
    Ok(url::Url::parse(url)?
        .query_pairs()
        .find(|(k, _)| k == name)
        .map(|(_, v)| v.into_owned()))
}

fn epoch(text: &str) -> Result<i64> {
    Ok(chrono::DateTime::parse_from_rfc3339(text)?.timestamp())
}

/// 呼び出しが失敗し、指定のコードであることを求める
async fn expect_code(c: &McpClient, tool: &str, args: Value, code: &str) -> Result<Value> {
    let e = call_err(c, tool, args).await?;
    ensure!(e["code"] == code, "Expected {code}: {e}");
    no_fakes(&e.to_string())?;
    Ok(e)
}

/// 4ツールを、既定のアカウントへ最小の入力で呼ぶ（名前, 入力）
fn all_tools() -> [(&'static str, Value); 4] {
    [
        ("get_my_posts", json!({})),
        ("get_tweets", json!({"tweetIds":["502"]})),
        ("get_following_feed", json!({})),
        ("search_tweets", json!({"keyword":"fake phrase"})),
    ]
}

pub fn run(h: &Arc<Harness>) {
    contract(h);
    reading(h);
    continuation(h);
    failures(h);
    accounts(h);
    guard_and_cancel(h);
    delayed_screens(h);
}

/// 遅れて届く・描画される画面と、時間の上限
fn delayed_screens(h: &Arc<Harness>) {
    stopping_points(h);
    first_pages(h);
    case!(h, "get_tweets keeps what it read when the time runs out", {
        // (場面, 取れる数)。応答が無い・別の投稿の応答だけ・読み込みが終わらない（応答は無い・届く）・
        // レート制限の確認が返らない
        for (scene, kept) in [
            ("detail-silent-503", 1),
            ("detail-partial-503", 1),
            ("detail-noload-503,detail-silent-503", 1),
            ("detail-noload-503", 2),
            ("detail-silent-503,detail-probe-silent", 1),
        ] {
            let env = one_account(h, scene)?;
            let opts = Opts {
                read_wait_ms: Some("20000"),
                details_budget_ms: Some("2500"),
                ..Opts::default()
            };
            let mut c = env.spawn(&opts).await?;
            let v = call_ok(&c, "get_tweets", json!({"tweetIds":["502","503","504"]}))
                .await
                .context(scene)?;
            let all = ["502", "503", "504"];
            ids_are(&v, &all[..kept]).context(scene)?;
            ensure!(v["unfetchedIds"] == json!(all[kept..]), "{scene}: {v}");
            read_only(&env.trace("alice"))?;
            close(&mut c).await?;
        }
        // 429 が届いて読み込みが終わらないときは、未取得ではなくレート制限
        let env = one_account(h, "detail-noload-503,read-429")?;
        let opts = Opts {
            read_wait_ms: Some("20000"),
            details_budget_ms: Some("2500"),
            ..Opts::default()
        };
        let mut c = env.spawn(&opts).await?;
        expect_code(
            &c,
            "get_tweets",
            json!({"tweetIds":["503"]}),
            "RATE_LIMITED",
        )
        .await?;
        close(&mut c).await?;
    });
    case!(h, "A next page still loading is not reported as the end", {
        let env = one_account(h, "read-stuck-next")?;
        let mut c = env.spawn(&Opts::default()).await?;
        for (tool, args) in all_tools() {
            if tool == "get_tweets" {
                continue;
            }
            let v = call_ok(&c, tool, args).await?;
            ids_are(&v, &["900", "899", "898"])?;
            ensure!(
                v["coverage"]["reachedEnd"] == false
                    && v["coverage"]["stoppedBy"] == "timeout"
                    && v["nextCursor"].is_string(),
                "A pending next page was reported as the end for {tool}: {v}"
            );
        }
        close(&mut c).await?;
    });
    case!(
        h,
        "The DOM fallback matches texts by ID and waits for rendering",
        {
            let env = one_account(h, "read-dom")?;
            let mut c = env.spawn(&Opts::default()).await?;
            let v = call_ok(&c, "get_my_posts", json!({})).await?;
            ids_are(&v, &["700"])?;
            ensure!(
                v["tweets"][0]["text"] == "window text" && v["coverage"]["source"] == "dom",
                "The text of the visible post is missing: {v}"
            );
            close(&mut c).await?;
            // DOM 方式でも、次のページの要求が通信中なら末尾とは言わない
            let env = one_account(h, "read-dom,read-stuck-next")?;
            let mut c = env.spawn(&Opts::default()).await?;
            let v = call_ok(&c, "get_my_posts", json!({})).await?;
            ids_are(&v, &["700"])?;
            ensure!(
                v["coverage"]["reachedEnd"] == false && v["coverage"]["stoppedBy"] == "timeout",
                "A pending next page was reported as the end: {v}"
            );
            close(&mut c).await?;
            // 最初のページを読めなければ、最初に見えている画面の分だけを返し、末尾とは言わない（描画の途中でも抜けない）。
            // 続きは、応答を読めるときに同じ cursor で取れる
            for (scene, source, shown) in [
                ("", "dom", 2),
                (",read-mixed-burst", "dom", 2),
                // 画面の先頭の広告は返さずに数える（描き直しで印が外れても）
                (",read-dom-promoted", "dom", 2),
                // 2 ページ目だけを読めなければ、読めた応答の分だけを返す
                (",read-mixed-second", "network", 3),
            ] {
                let env = one_account(h, &format!("read-dom,read-dom-mixed{scene}"))?;
                let mut c = env.spawn(&Opts::default()).await?;
                let first = call_ok(&c, "get_my_posts", json!({})).await?;
                ids_are(&first, &ALL[..shown])?;
                ensure!(
                    first["coverage"]["source"] == source
                        && first["coverage"]["reachedEnd"] == false
                        && first["coverage"]["stoppedBy"] == "timeout"
                        && first["hasNextPage"] == true
                        && first["nextCursor"].is_string()
                        && first["coverage"]["skippedPromoted"]
                            == u8::from(scene == ",read-dom-promoted")
                        && (0..shown)
                            .all(|i| (first["tweets"][i]["text"] == "window text")
                                == (source == "dom")),
                    "{scene}: The unread posts were not reported: {first}"
                );
                // 続きを読む回は、画面とのつながりを確かめられないので、画面の投稿を返さない
                let args = json!({"cursor": first["nextCursor"]});
                let v = call_ok(&c, "get_my_posts", args.clone()).await?;
                ids_are(&v, &[])?;
                ensure!(
                    v["hasNextPage"] == true
                        && v["nextCursor"].is_null()
                        && v["coverage"]["reachedEnd"] == false
                        && v["coverage"]["tweetContinuationUnavailableReason"] == "scroll_limit",
                    "{scene}: An unreadable page was reported as the end: {v}"
                );
                env.scene("alice", "")?;
                let v = call_ok(&c, "get_my_posts", args).await?;
                ids_are(&v, &ALL[shown..])?;
                ensure!(v["nextCursor"].is_null(), "The list went back: {v}");
                close(&mut c).await?;
            }
            let env = one_account(h, "detail-dom-late")?;
            let mut c = env.spawn(&Opts::default()).await?;
            let v = call_ok(&c, "get_tweets", json!({"tweetIds":["502"]})).await?;
            ids_are(&v, &["502"])?;
            ensure!(v["coverage"]["source"] == "dom", "{v}");
            close(&mut c).await?;
        }
    );
    case!(
        h,
        "A long list with a pinned post continues without loss",
        {
            let env = one_account(h, "read-pinned-long")?;
            let mut c = env.spawn(&Opts::default()).await?;
            let first = call_ok(&c, "get_my_posts", json!({"limit": 50})).await?;
            let second = call_ok(
                &c,
                "get_my_posts",
                json!({"limit": 50, "cursor": first["nextCursor"]}),
            )
            .await?;
            // 固定した 850 を先頭に返し、本来の位置では返さない
            let mut all = vec!["850".to_string()];
            all.extend(
                (831..=900)
                    .rev()
                    .filter(|n| *n != 850)
                    .map(|n| n.to_string()),
            );
            let all: Vec<&str> = all.iter().map(String::as_str).collect();
            ids_are(&first, &all[..50])?;
            ids_are(&second, &all[50..])?;
            ensure!(second["nextCursor"].is_null(), "{second}");
            close(&mut c).await?;
        }
    );
    case!(
        h,
        "The DOM fallback does not read the screen before the Following switch",
        {
            for sort in ["", ",following-sort-popular"] {
                let env = one_account(h, &format!("read-dom,read-dom-stale{sort}"))?;
                let mut c = env.spawn(&Opts::default()).await?;
                let v = call_ok(&c, "get_following_feed", json!({}))
                    .await
                    .with_context(|| format!("sort: {sort}"))?;
                ids_are(&v, &["700"])?;
                close(&mut c).await?;
            }
            for sort in ["", ",following-sort-popular"] {
                let env = one_account(h, &format!("read-dom,read-dom-stuck{sort}"))?;
                let mut c = env.spawn(&Opts::default()).await?;
                expect_code(
                    &c,
                    "get_following_feed",
                    json!({}),
                    "BROWSER_UNEXPECTED_SCREEN",
                )
                .await?;
                close(&mut c).await?;
            }
        }
    );
    case!(
        h,
        "Late Following tabs and sort menu marks are waited for",
        {
            for scene in [
                "following-tabs-late",
                "following-sort-popular,following-sort-late",
            ] {
                let env = one_account(h, scene)?;
                let mut c = env.spawn(&Opts::default()).await?;
                let v = call_ok(&c, "get_following_feed", json!({}))
                    .await
                    .context(scene)?;
                ids_are(&v, &ALL)?;
                close(&mut c).await?;
            }
        }
    );
    case!(
        h,
        "Requests in flight when the Following view is switched are not read",
        {
            for scene in [
                "following-inflight",
                "following-sort-popular,following-sort-inflight",
            ] {
                let env = one_account(h, scene)?;
                let mut c = env.spawn(&Opts::default()).await?;
                let v = call_ok(&c, "get_following_feed", json!({}))
                    .await
                    .context(scene)?;
                ids_are(&v, &ALL)?;
                close(&mut c).await?;
            }
        }
    );
    case!(
        h,
        "A human check that appears after the account check is reported as such",
        {
            let env = one_account(h, "human-check-after-home")?;
            for (tool, args) in all_tools() {
                let on_tab = tool == "get_following_feed";
                env.scene(
                    "alice",
                    if on_tab {
                        "human-check-on-tab"
                    } else {
                        "human-check-after-home"
                    },
                )?;
                let mut c = env.spawn(&Opts::default()).await?;
                let e = call_err(&c, tool, args).await?;
                ensure!(
                    e["code"] == "HUMAN_CHECK_REQUIRED"
                        && e["browserSession"].is_null()
                        && e["nextStep"]
                            .as_str()
                            .is_some_and(|s| s.contains("login_account")),
                    "Unexpected result for {tool}: {e}"
                );
                close(&mut c).await?;
            }
            // 読み始めた後に移ったのなら、読めた分を返し、末尾とは言わない
            env.scene("alice", "human-check-on-scroll")?;
            let mut c = env.spawn(&Opts::default()).await?;
            let v = call_ok(&c, "get_my_posts", json!({})).await?;
            ids_are(&v, &ALL[..3])?;
            ensure!(
                v["coverage"]["stoppedBy"] == "timeout" && v["hasNextPage"] == true,
                "A human check was taken for the end: {v}"
            );
            // 続きの境界まで読み飛ばしている間（0 件）に移ったのなら、空の成功にしない
            let cursor = v["nextCursor"].clone();
            let more = call_err(&c, "get_my_posts", json!({"cursor": cursor})).await?;
            ensure!(
                more["code"] == "HUMAN_CHECK_REQUIRED",
                "Unexpected result: {more}"
            );
            // 0 件で次のページの cursor がある間に移った場合も、同じ
            env.scene("alice", "human-check-on-scroll,read-empty-stuck")?;
            let empty = call_err(&c, "get_my_posts", json!({})).await?;
            ensure!(
                empty["code"] == "HUMAN_CHECK_REQUIRED",
                "Unexpected result: {empty}"
            );
            close(&mut c).await?;
        }
    );
    case!(
        h,
        "Requests of the page before the navigation are not read",
        {
            let env = one_account(h, "read-stale-loader")?;
            let mut c = env.spawn(&Opts::default()).await?;
            for (tool, args) in all_tools() {
                if tool == "get_tweets" || tool == "get_following_feed" {
                    continue;
                }
                let v = call_ok(&c, tool, args).await?;
                ids_are(&v, &ALL)?;
            }
            close(&mut c).await?;
        }
    );
}

/// 応答が止まった所が、末尾か時間切れか
fn stopping_points(h: &Arc<Harness>) {
    case!(h, "Posts with a Bottom cursor are not taken for the end", {
        for (scene, shown, stopped) in [
            ("read-tail-more", ALL.len(), "end"),
            ("read-tail-stuck", 3, "timeout"),
        ] {
            let env = one_account(h, scene)?;
            let mut c = env.spawn(&Opts::default()).await?;
            for (tool, args) in all_tools() {
                if tool == "get_tweets" {
                    continue;
                }
                let v = call_ok(&c, tool, args).await?;
                ids_are(&v, &ALL[..shown]).with_context(|| format!("{scene} {tool}"))?;
                ensure!(
                    v["coverage"]["stoppedBy"] == stopped
                        && v["nextCursor"].is_string() == (stopped == "timeout"),
                    "{scene}: Unexpected stop for {tool}: {v}"
                );
            }
            close(&mut c).await?;
        }
        // 続きで返す投稿が無くても、空のページで末尾が確かなら end
        let env = one_account(h, "read-tail-empty")?;
        let mut c = env.spawn(&Opts::default()).await?;
        let first = call_ok(&c, "get_my_posts", json!({"limit": 6})).await?;
        ids_are(&first, &ALL)?;
        let args = json!({"cursor": first["nextCursor"]});
        let v = call_ok(&c, "get_my_posts", args).await?;
        ids_are(&v, &[])?;
        ensure!(
            v["coverage"]["stoppedBy"] == "end" && v["hasNextPage"] == false,
            "The confirmed end was a dead end: {v}"
        );
        close(&mut c).await?;
    });
}

/// 最初に届いた応答が、最初のページかどうか
fn first_pages(h: &Arc<Harness>) {
    case!(h, "The posts on screen tell the first page", {
        for (scene, source, expected) in [
            (
                "read-relay,read-first-lost,read-first-post,read-first-overlap",
                "dom",
                &["900", "899"][..],
            ),
            ("read-post-ad", "network", &["900", "899", "898"][..]),
            ("read-post-repost", "network", &["900", "899", "898"][..]),
            // 固定投稿は、応答では一覧の後ろにある
            ("read-post-pinned", "network", &["850", "900", "899"][..]),
            // 先頭の投稿が窓の外でも、描画されている一覧の先頭で比べる
            (
                "read-post-ad,read-top-hidden",
                "network",
                &["900", "899", "898"][..],
            ),
            (
                "read-relay,read-first-lost,read-first-post,read-first-overlap,read-top-hidden",
                "dom",
                &[][..],
            ),
            // 画面の先頭と同じ投稿が、続きのページにもある
            (
                "read-relay,read-first-lost,read-first-post,read-first-repost",
                "dom",
                &["777", "899"][..],
            ),
            // 空の続きのページは、末尾の 0 件ではない
            (
                "read-relay,read-first-lost,read-first-post,read-first-empty",
                "dom",
                &["900", "899"][..],
            ),
        ] {
            let env = one_account(h, scene)?;
            let mut c = env.spawn(&Opts::default()).await?;
            let v = call_ok(&c, "get_my_posts", json!({})).await?;
            ids_are(&v, expected).context(scene)?;
            ensure!(
                v["coverage"]["source"] == source
                    && (source == "network" || v["coverage"]["reachedEnd"] == false),
                "{scene}: {v}"
            );
            close(&mut c).await?;
        }
    });
    case!(h, "A selected Following tab falls back to the screen", {
        let env = one_account(h, "read-relay,following-selected,read-home-unread,read-dom")?;
        let mut c = env.spawn(&Opts::default()).await?;
        let v = call_ok(&c, "get_following_feed", json!({})).await?;
        ids_are(&v, &["700"])?;
        ensure!(v["coverage"]["source"] == "dom", "{v}");
        close(&mut c).await?;
    });
    case!(
        h,
        "A continuation page after the Following switch is not the first",
        {
            for (scene, source, shown) in [
                ("following-next-first", "network", 3),
                ("following-next-only", "dom", 0),
                ("following-next-last", "network", 3),
                ("following-next-first,following-next-post", "dom", 2),
                // 切り替える前の画面で広告だった 900 も、切り替えた後は落とさない
                (
                    "following-next-first,following-next-post,following-next-late",
                    "dom",
                    2,
                ),
                ("following-next-post", "network", ALL.len()),
            ] {
                let env = one_account(h, scene)?;
                let mut c = env.spawn(&Opts::default()).await?;
                let v = call_ok(&c, "get_following_feed", json!({})).await?;
                ids_are(&v, &ALL[..shown]).context(scene)?;
                // 飛ばした続きが今の一覧のものなら間が抜けるので、最初のページで止めて続きの cursor を返す
                ensure!(
                    v["coverage"]["source"] == source
                        && v["coverage"]["reachedEnd"] == (shown == ALL.len())
                        && (shown == ALL.len()
                            || v["coverage"]["stoppedBy"] == "timeout"
                                && v["nextCursor"].is_string() == (shown > 0)),
                    "{scene}: {v}"
                );
                close(&mut c).await?;
            }
        }
    );
}

fn contract(h: &Arc<Harness>) {
    case!(h, "Read tools are listed with the browser-era inputs", {
        let env = one_account(h, "")?;
        let mut c = env.spawn(&Opts::default()).await?;
        let listed = c.request("tools/list", json!({})).await?;
        let tools = listed["tools"].as_array().context("No tools")?;
        let find = |name: &str| -> Result<&Value> {
            tools
                .iter()
                .find(|t| t["name"] == name)
                .with_context(|| format!("Missing tool {name}"))
        };
        for name in ["get_following_feed", "search_tweets"] {
            let props = &find(name)?["inputSchema"]["properties"];
            ensure!(
                props.get("maxAccounts").is_none() && props.get("followingCursor").is_none(),
                "{name} still has the retired inputs"
            );
        }
        for name in ["get_my_posts", "get_following_feed", "search_tweets"] {
            ensure!(
                find(name)?["inputSchema"]["properties"]["limit"]["maximum"] == 50,
                "{name} has no limit"
            );
        }
        for name in [
            "get_my_posts",
            "get_tweets",
            "get_following_feed",
            "search_tweets",
        ] {
            let description = find(name)?["description"].as_str().unwrap_or_default();
            ensure!(
                description.is_ascii()
                    && !description.to_lowercase().contains("twitterapi")
                    && !description.to_lowercase().contains("billed"),
                "{name} has a stale description"
            );
        }
        close(&mut c).await?;
    });
    case!(h, "Invalid read input is refused before Chrome starts", {
        let env = one_account(h, "")?;
        let mut c = env.spawn(&Opts::default()).await?;
        // 入力の形の違反は MCP の引数検査で、語句・日時・cursor の違反は読み取りの入口で断る。
        for (tool, args) in [
            ("get_my_posts", json!({"limit":0})),
            ("get_my_posts", json!({"limit":51})),
            ("get_my_posts", json!({"cursor":""})),
            ("get_tweets", json!({"tweetIds":["abc"]})),
            ("get_tweets", json!({"tweetIds":[]})),
            ("search_tweets", json!({})),
        ] {
            ensure!(
                c.call_tool(tool, args.clone()).await.is_err(),
                "{tool} accepted {args}"
            );
        }
        for (tool, args, code) in [
            ("search_tweets", json!({"keyword":"a\"b"}), "INVALID_SEARCH"),
            (
                "search_tweets",
                json!({"keyword":"a","startTime":"2026-10-01"}),
                "INVALID_SEARCH",
            ),
            (
                "search_tweets",
                json!({"keyword":"a","startTime":"2026-10-02T00:00:00Z","endTime":"2026-10-01T00:00:00Z"}),
                "INVALID_SEARCH",
            ),
            (
                "get_my_posts",
                json!({"cursor":"not-a-cursor"}),
                "INVALID_CURSOR",
            ),
            (
                "get_following_feed",
                json!({"cursor":"plumivox-cursor.v2.abc"}),
                "INVALID_CURSOR",
            ),
        ] {
            expect_code(&c, tool, args, code).await?;
        }
        ensure!(
            env.trace("alice").is_empty(),
            "Chrome was used for an invalid input"
        );
        close(&mut c).await?;
    });
}

fn reading(h: &Arc<Harness>) {
    case!(
        h,
        "get_my_posts reads the profile and scrolls to the end",
        {
            let env = one_account(h, "")?;
            let mut c = env.spawn(&Opts::default()).await?;
            let v = call_ok(&c, "get_my_posts", json!({})).await?;
            ids_are(&v, &ALL)?;
            ensure!(
                v["account"] == "main"
                    && v["hasNextPage"] == false
                    && v["nextCursor"].is_null()
                    && v["coverage"]["source"] == "network"
                    && v["coverage"]["reachedEnd"] == true
                    && v["coverage"]["stoppedBy"] == "end"
                    && v["coverage"]["skippedPromoted"] == 0
                    && v["coverage"]["scrolls"].as_u64().unwrap_or(0) >= 1,
                "Unexpected result: {v}"
            );
            let first = &v["tweets"][0];
            ensure!(
                first["url"] == "https://x.com/i/status/900"
                    && first["author"]["userName"] == "carol"
                    && first["text"] == "page text 900"
                    && first["createdAt"].is_string()
                    && first["isReply"] == false,
                "Unexpected post fields: {first}"
            );
            let with_replies = call_ok(&c, "get_my_posts", json!({"includeReplies":true})).await?;
            ids_are(&with_replies, &ALL)?;
            let trace = env.trace("alice");
            ensure!(
                navigations(&trace)
                    == [
                        HOME,
                        "https://x.com/alice",
                        HOME,
                        "https://x.com/alice/with_replies"
                    ],
                "Unexpected pages: {:?}",
                navigations(&trace)
            );
            ensure!(launches(&trace) == 2, "Chrome was not closed after a read");
            read_only(&trace)?;
            no_guard(&env)?;
            scan_state(&env, &[])?;
            close(&mut c).await?;
        }
    );
    case!(
        h,
        "On the new screen the first page is read from the HTML and the rest from api.x.com",
        {
            let env = one_account(h, "read-relay,read-promoted")?;
            let mut c = env.spawn(&Opts::default()).await?;
            for (tool, args) in [
                ("get_my_posts", json!({})),
                ("search_tweets", json!({"keyword":"fake phrase"})),
                ("get_following_feed", json!({})),
            ] {
                let v = call_ok(&c, tool, args).await.context(tool)?;
                ids_are(&v, &ALL)?;
                let first = &v["tweets"][0];
                ensure!(
                    v["coverage"]["source"] == "network"
                        && v["coverage"]["stoppedBy"] == "end"
                        && v["coverage"]["skippedPromoted"] == 1
                        && first["text"] == "page text 900"
                        && first["author"]["userName"] == "carol"
                        && first["createdAt"] == "Wed Oct 10 20:19:24 +0000 2018"
                        && first["isReply"] == false,
                    "Unexpected result of {tool}: {v}"
                );
            }
            let v = call_ok(&c, "get_tweets", json!({"tweetIds":["502","503"]})).await?;
            ids_are(&v, &["502", "503"])?;
            ensure!(v["coverage"]["source"] == "network", "{v}");
            close(&mut c).await?;
            // 「フォロー中」が最初から選ばれていれば、押さずにホームの HTML の最初のページから読む
            env.scene("alice", "read-relay,following-selected")?;
            let mut c = env.spawn(&Opts::default()).await?;
            let v = call_ok(&c, "get_following_feed", json!({})).await?;
            ids_are(&v, &ALL)?;
            close(&mut c).await?;
            // 前の投稿のページに遅れて出た errors だけの詳細を、次の投稿の結果と取り違えない
            env.scene("alice", "read-relay,detail-late")?;
            let mut c = env.spawn(&Opts::default()).await?;
            let v = call_ok(&c, "get_tweets", json!({"tweetIds":["502","503"]})).await?;
            ids_are(&v, &["502", "503"])?;
            close(&mut c).await?;
            // HTML 自体が 429 なら、時間切れまで待たずレート制限として止める
            env.scene("alice", "read-relay,read-429")?;
            let mut c = env.spawn(&Opts::default()).await?;
            for (tool, args) in [
                ("get_my_posts", json!({})),
                ("get_tweets", json!({"tweetIds":["502"]})),
            ] {
                expect_code(&c, tool, args, "RATE_LIMITED").await?;
            }
            read_only(&env.trace("alice"))?;
            no_guard(&env)?;
            scan_state(&env, &[])?;
            close(&mut c).await?;
        }
    );
    case!(
        h,
        "A next page that arrives before an unreadable first page does not hide the first page",
        {
            for lost in [
                "read-first-lost",
                "read-first-changed",
                "read-first-lost,read-first-post",
                "read-first-changed,read-first-post",
                // 広告の印は、最初のページかを確かめる間だけ付いている
                "read-first-lost,read-first-post,read-dom-promoted",
                "read-first-late",
                "read-first-late,read-first-post",
            ] {
                // HTML が後から届くなら応答だけで読み、届かなければ、最初に見えている画面の分だけを返す
                let (source, shown) = if lost.starts_with("read-first-late") {
                    ("network", ALL.len())
                } else {
                    ("dom", 2)
                };
                let env = one_account(h, &format!("read-relay,following-selected,{lost}"))?;
                let mut c = env.spawn(&Opts::default()).await?;
                for (tool, args) in [
                    ("get_my_posts", json!({})),
                    ("search_tweets", json!({"keyword":"fake phrase"})),
                    ("get_following_feed", json!({})),
                ] {
                    let ads = lost.ends_with("read-dom-promoted");
                    if ads && tool != "get_my_posts" {
                        continue;
                    }
                    let v = call_ok(&c, tool, args).await.context(tool)?;
                    ids_are(&v, &ALL[..shown])?;
                    ensure!(v["coverage"]["skippedPromoted"] == u8::from(ads), "{v}");
                    ensure!(
                        v["coverage"]["source"] == source
                            && v["hasNextPage"] == (source == "dom")
                            && (0..shown)
                                .all(|i| (v["tweets"][i]["text"] == "window text")
                                    == (source == "dom")),
                        "{lost} {tool}: {v}"
                    );
                }
                close(&mut c).await?;
            }
        }
    );
    case!(h, "search_tweets opens the search page with the period", {
        let env = one_account(h, "")?;
        let mut c = env.spawn(&Opts::default()).await?;
        let start = "2026-10-01T00:00:00+09:00";
        let end = "2026-10-02T00:00:00+09:00";
        let v = call_ok(
            &c,
            "search_tweets",
            json!({"keyword":"fake phrase","startTime":start,"endTime":end}),
        )
        .await?;
        ids_are(&v, &ALL)?;
        ensure!(
            v["scope"] == "all"
                && v["keyword"] == "fake phrase"
                && v["startTime"] == "2026-09-30T15:00:00Z"
                && v["endTime"] == "2026-10-01T15:00:00Z"
                && v["coverage"]["source"] == "network",
            "Unexpected result: {v}"
        );
        let following = call_ok(
            &c,
            "search_tweets",
            json!({"keyword":"fake phrase","scope":"following"}),
        )
        .await?;
        ensure!(following["scope"] == "following");
        let trace = env.trace("alice");
        let pages = navigations(&trace);
        ensure!(pages.len() == 4 && pages[0] == HOME && pages[2] == HOME);
        ensure!(
            query_of(&pages[1])?
                == format!(
                    "\"fake phrase\" since_time:{} until_time:{}",
                    epoch(start)?,
                    epoch(end)?
                )
                && flag(&pages[1], "f")?.as_deref() == Some("live")
                && flag(&pages[1], "pf")?.is_none()
                && pages[1].starts_with("https://x.com/search?")
                && !pages[1].contains('+'),
            "Unexpected search URL: {}",
            pages[1]
        );
        ensure!(
            query_of(&pages[3])? == "\"fake phrase\""
                && flag(&pages[3], "pf")?.as_deref() == Some("on"),
            "Unexpected following search URL: {}",
            pages[3]
        );
        read_only(&trace)?;
        no_guard(&env)?;
        close(&mut c).await?;
    });
    case!(
        h,
        "get_tweets opens each post and reports what it did not find",
        {
            let env = one_account(h, "")?;
            let mut c = env.spawn(&Opts::default()).await?;
            let v = call_ok(&c, "get_tweets", json!({"tweetIds":["502","503","502"]})).await?;
            ids_are(&v, &["502", "503"])?;
            ensure!(
                v["unfetchedIds"] == json!([])
                    && v["coverage"]["source"] == "network"
                    && v["account"] == "main",
                "Unexpected result: {v}"
            );
            let trace = env.trace("alice");
            ensure!(
                navigations(&trace)
                    == [
                        HOME,
                        "https://x.com/i/status/502",
                        "https://x.com/i/status/503"
                    ],
                "Unexpected pages: {:?}",
                navigations(&trace)
            );
            read_only(&trace)?;
            close(&mut c).await?;
            // 開いたページに目的の投稿が無いときは、削除と断定せず、結果に含めない。
            let env = one_account(h, "detail-missing")?;
            let mut c = env.spawn(&Opts::default()).await?;
            let v = call_ok(&c, "get_tweets", json!({"tweetIds":["502"]})).await?;
            ids_are(&v, &[])?;
            ensure!(v["unfetchedIds"] == json!([]), "Unexpected: {v}");
            close(&mut c).await?;
        }
    );
    case!(
        h,
        "get_following_feed reads the Following tab after switching to it",
        {
            let env = one_account(h, "")?;
            let mut c = env.spawn(&Opts::default()).await?;
            let v = call_ok(&c, "get_following_feed", json!({})).await?;
            ids_are(&v, &ALL)?;
            ensure!(
                v["coverage"]["source"] == "network"
                    && v["coverage"]["stoppedBy"] == "end"
                    && v.get("followingCursor").is_none()
                    && v["coverage"].get("followingNextCursor").is_none()
                    && v["coverage"].get("maxAccounts").is_none(),
                "Unexpected result: {v}"
            );
            let trace = env.trace("alice");
            ensure!(
                navigations(&trace) == [HOME, HOME],
                "Unexpected pages: {:?}",
                navigations(&trace)
            );
            // 押したのは 2 番目のタブ（座標 320..520, 60..100）だけで、投稿ボタンではない。
            let presses: Vec<(f64, f64)> = trace
                .iter()
                .filter(|e| {
                    e["method"] == "Input.dispatchMouseEvent"
                        && e["params"]["type"] == "mousePressed"
                })
                .map(|e| {
                    (
                        e["params"]["x"].as_f64().unwrap_or(-1.0),
                        e["params"]["y"].as_f64().unwrap_or(-1.0),
                    )
                })
                .collect();
            ensure!(
                presses.len() == 1
                    && (320.0..=520.0).contains(&presses[0].0)
                    && (60.0..=100.0).contains(&presses[0].1),
                "Unexpected clicks: {presses:?}"
            );
            read_only(&trace)?;
            no_guard(&env)?;
            close(&mut c).await?;
        }
    );
    case!(h, "Zero results and ads are reported in the coverage", {
        let env = one_account(h, "read-zero")?;
        let mut c = env.spawn(&Opts::default()).await?;
        for (tool, args) in all_tools() {
            if tool == "get_tweets" {
                continue; // 詳細ページは一覧の場面の影響を受けない
            }
            let v = call_ok(&c, tool, args).await?;
            ids_are(&v, &[])?;
            ensure!(
                v["hasNextPage"] == false
                    && v["nextCursor"].is_null()
                    && (tool == "get_tweets" || v["coverage"]["reachedEnd"] == true),
                "Unexpected empty result for {tool}: {v}"
            );
        }
        close(&mut c).await?;
        let env = one_account(h, "read-promoted")?;
        let mut c = env.spawn(&Opts::default()).await?;
        let v = call_ok(&c, "get_my_posts", json!({})).await?;
        ids_are(&v, &ALL)?;
        ensure!(
            v["coverage"]["skippedPromoted"] == 1,
            "Ads were not counted: {v}"
        );
        close(&mut c).await?;
    });
}

fn continuation(h: &Arc<Harness>) {
    case!(h, "get_my_posts continues from a v3 cursor", {
        let env = one_account(h, "")?;
        let mut c = env.spawn(&Opts::default()).await?;
        let first = call_ok(&c, "get_my_posts", json!({"limit":4})).await?;
        ids_are(&first, &["900", "899", "898", "897"])?;
        let cursor = first["nextCursor"]
            .as_str()
            .context("No cursor")?
            .to_owned();
        ensure!(
            first["hasNextPage"] == true
                && first["coverage"]["stoppedBy"] == "limit"
                && first["coverage"]["tweetContinuationAvailable"] == true
                && cursor.starts_with("plumivox-cursor.v3."),
            "Unexpected first page: {first}"
        );
        let next = call_ok(&c, "get_my_posts", json!({"limit":4,"cursor":cursor})).await?;
        ids_are(&next, &["896", "895"])?;
        ensure!(
            next["hasNextPage"] == false && next["nextCursor"].is_null(),
            "Unexpected second page: {next}"
        );
        // 別の条件・別のツール・別のアカウントの cursor は、Chrome を起動せずに断る。
        let before = env.trace("alice").len();
        expect_code(
            &c,
            "get_my_posts",
            json!({"includeReplies":true,"cursor":cursor}),
            "INVALID_CURSOR",
        )
        .await?;
        expect_code(
            &c,
            "get_following_feed",
            json!({"cursor":cursor}),
            "INVALID_CURSOR",
        )
        .await?;
        expect_code(
            &c,
            "search_tweets",
            json!({"keyword":"fake phrase","cursor":cursor}),
            "INVALID_CURSOR",
        )
        .await?;
        ensure!(
            env.trace("alice").len() == before,
            "An invalid cursor started Chrome"
        );
        read_only(&env.trace("alice"))?;
        close(&mut c).await?;
    });
    case!(h, "search_tweets continues with an earlier period", {
        let env = one_account(h, "")?;
        let mut c = env.spawn(&Opts::default()).await?;
        let args = json!({"keyword":"fake phrase","startTime":"2018-10-10T00:00:00Z","endTime":"2018-10-11T00:00:00Z","limit":4});
        let first = call_ok(&c, "search_tweets", args.clone()).await?;
        ids_are(&first, &["900", "899", "898", "897"])?;
        let cursor = first["nextCursor"]
            .as_str()
            .context("No cursor")?
            .to_owned();
        let mut again = args.clone();
        again["cursor"] = json!(cursor);
        let next = call_ok(&c, "search_tweets", again).await?;
        // 境界の投稿（897）以降だけが続きになる。
        ids_are(&next, &["896", "895"])?;
        let pages = navigations(&env.trace("alice"));
        let boundary = epoch("2018-10-10T20:19:24Z")? + 1;
        ensure!(
            pages.len() == 4
                && query_of(&pages[3])?.ends_with(&format!("until_time:{boundary}"))
                && query_of(&pages[3])?
                    .contains(&format!("since_time:{}", epoch("2018-10-10T00:00:00Z")?)),
            "The continuation did not narrow the period: {pages:?}"
        );
        // 条件を変えた cursor は断る。
        let mut other = args.clone();
        other["keyword"] = json!("another phrase");
        other["cursor"] = first["nextCursor"].clone();
        expect_code(&c, "search_tweets", other, "INVALID_CURSOR").await?;
        close(&mut c).await?;
    });
    case!(h, "get_following_feed continues from a v3 cursor", {
        let env = one_account(h, "")?;
        let mut c = env.spawn(&Opts::default()).await?;
        let first = call_ok(&c, "get_following_feed", json!({"limit":2})).await?;
        ids_are(&first, &["900", "899"])?;
        ensure!(
            first["coverage"]["stoppedBy"] == "limit",
            "Unexpected first page: {first}"
        );
        let next = call_ok(
            &c,
            "get_following_feed",
            json!({"limit":10,"cursor":first["nextCursor"]}),
        )
        .await?;
        ids_are(&next, &["898", "897", "896", "895"])?;
        close(&mut c).await?;
    });
}

fn failures(h: &Arc<Harness>) {
    case!(h, "An X rate limit is RATE_LIMITED and is not retried", {
        for scene in ["read-429", "read-rate-screen"] {
            let env = one_account(h, scene)?;
            let mut c = env.spawn(&Opts::default()).await?;
            let mut expected = vec![];
            for (tool, args) in all_tools() {
                if scene == "read-rate-screen" && tool == "get_tweets" {
                    continue;
                }
                let e = expect_code(&c, tool, args, "RATE_LIMITED").await?;
                ensure!(
                    !e.to_string().contains("fake rate text"),
                    "X's text leaked for {tool}"
                );
            }
            for (tool, _) in all_tools() {
                if scene == "read-rate-screen" && tool == "get_tweets" {
                    continue;
                }
                match tool {
                    "get_my_posts" => expected.extend([HOME, "https://x.com/alice"]),
                    "get_tweets" => expected.extend([HOME, "https://x.com/i/status/502"]),
                    "get_following_feed" => expected.extend([HOME, HOME]),
                    _ => {
                        expected.extend([HOME, "https://x.com/search?q=%22fake%20phrase%22&f=live"])
                    }
                }
            }
            // どの呼び出しも、ページを開き直したり読み直したりしない。
            let trace = env.trace("alice");
            ensure!(
                navigations(&trace) == expected,
                "A rate-limited read was retried: {:?}",
                navigations(&trace)
            );
            read_only(&trace)?;
            no_guard(&env)?;
            scan_state(&env, &[])?;
            close(&mut c).await?;
        }
    });
    case!(
        h,
        "An errors-only 200 body fails a list but only leaves a missing ID out of get_tweets",
        {
            let env = one_account(h, "read-errors-only")?;
            let mut c = env.spawn(&Opts::default()).await?;
            for (tool, args) in all_tools() {
                if tool == "get_tweets" {
                    let v = call_ok(&c, tool, args).await?;
                    ensure!(
                        v["tweets"] == json!([]) && v["unfetchedIds"] == json!([]),
                        "A missing ID was not left out quietly: {v}"
                    );
                } else {
                    expect_code(&c, tool, args, "BROWSER_UNEXPECTED_SCREEN").await?;
                }
            }
            read_only(&env.trace("alice"))?;
            scan_state(&env, &["fake x error text"])?;
            close(&mut c).await?;
            ensure!(
                !c.stderr().contains("fake x error text"),
                "X's error text leaked into the diagnostics"
            );
        }
    );
    case!(
        h,
        "A late page after an empty first page is read; one that never comes is a timeout",
        {
            let env = one_account(h, "read-empty-late")?;
            let mut c = env.spawn(&Opts::default()).await?;
            for (tool, args) in all_tools() {
                if tool == "get_tweets" {
                    continue;
                }
                let v = call_ok(&c, tool, args).await?;
                ids_are(&v, &["900", "899", "898"])?;
            }
            close(&mut c).await?;
            let env = one_account(h, "read-empty-stuck")?;
            let mut c = env.spawn(&Opts::default()).await?;
            for (tool, args) in all_tools() {
                if tool == "get_tweets" {
                    continue;
                }
                let v = call_ok(&c, tool, args).await?;
                ids_are(&v, &[])?;
                ensure!(
                    v["coverage"]["reachedEnd"] == false
                        && v["coverage"]["stoppedBy"] == "timeout"
                        && v["coverage"]["source"] == "network",
                    "A missing next page was reported as the end for {tool}: {v}"
                );
            }
            close(&mut c).await?;
        }
    );
    case!(h, "An unrecognized 200 body is not reported as the end", {
        let env = one_account(h, "read-data-empty")?;
        let mut c = env.spawn(&Opts::default()).await?;
        for (tool, args) in all_tools() {
            if tool == "get_tweets" {
                continue;
            }
            let v = call_ok(&c, tool, args).await?;
            ids_are(&v, &[])?;
            ensure!(
                v["coverage"]["reachedEnd"] == false && v["coverage"]["source"] == "dom",
                "An unrecognized body was reported as the end for {tool}: {v}"
            );
        }
        read_only(&env.trace("alice"))?;
        close(&mut c).await?;
    });
    case!(
        h,
        "An empty first page with a Bottom cursor does not end the read",
        {
            let env = one_account(h, "read-empty-first")?;
            let mut c = env.spawn(&Opts::default()).await?;
            for (tool, args) in all_tools() {
                if tool == "get_tweets" {
                    continue;
                }
                let v = call_ok(&c, tool, args).await?;
                ids_are(&v, &["900", "899", "898"])?;
            }
            close(&mut c).await?;
        }
    );
    case!(
        h,
        "A page that never answers is BROWSER_UNEXPECTED_SCREEN",
        {
            let env = one_account(h, "read-silent")?;
            let mut c = env.spawn(&Opts::default()).await?;
            for (tool, args) in all_tools() {
                expect_code(&c, tool, args, "BROWSER_UNEXPECTED_SCREEN").await?;
            }
            read_only(&env.trace("alice"))?;
            close(&mut c).await?;
        }
    );
    case!(
        h,
        "The Following switch is confirmed only by a request after the click",
        {
            // 本人確認のホームで「フォロー中」の応答が先に出ていても、それを切り替えの確認と取り違えない。
            let env = one_account(h, "following-stale-broken")?;
            let mut c = env.spawn(&Opts::default()).await?;
            let e = expect_code(
                &c,
                "get_following_feed",
                json!({}),
                "BROWSER_UNEXPECTED_SCREEN",
            )
            .await?;
            ensure!(
                e["message"]
                    .as_str()
                    .is_some_and(|m| m.contains("Switching to the Following timeline")),
                "The switch was not the failing step: {e}"
            );
            close(&mut c).await?;
            // 切り替えが効けば、先に出ていた応答の投稿は結果に混ざらない。
            let env = one_account(h, "following-stale")?;
            let mut c = env.spawn(&Opts::default()).await?;
            let v = call_ok(&c, "get_following_feed", json!({})).await?;
            ids_are(&v, &ALL)?;
            close(&mut c).await?;
        }
    );
    case!(h, "get_following_feed always reads the latest order", {
        // (場面, 押す回数, Escape を送るか)。人気順ならメニューで最新を選び、最新順ならメニューを閉じるだけ
        for (scene, clicks, escaped) in [
            ("following-sort-popular", 3, false),
            (
                "read-relay,following-selected,following-sort-popular",
                2,
                false,
            ),
            ("following-sort-latest", 2, true),
        ] {
            let env = one_account(h, scene)?;
            let mut c = env.spawn(&Opts::default()).await?;
            let v = call_ok(&c, "get_following_feed", json!({})).await?;
            ids_are(&v, &ALL)?;
            let trace = env.trace("alice");
            let count = |method: &str, kind: &str| {
                trace
                    .iter()
                    .filter(|e| e["method"] == method && e["params"]["type"] == kind)
                    .count()
            };
            ensure!(
                count("Input.dispatchMouseEvent", "mousePressed") == clicks
                    && (count("Input.dispatchKeyEvent", "rawKeyDown") == 1) == escaped,
                "Unexpected input in {scene}"
            );
            close(&mut c).await?;
        }
        // メニューが開かなければ、人気順のまま返さずに止める
        let env = one_account(h, "following-sort-stuck")?;
        let mut c = env.spawn(&Opts::default()).await?;
        let e = expect_code(
            &c,
            "get_following_feed",
            json!({}),
            "BROWSER_UNEXPECTED_SCREEN",
        )
        .await?;
        ensure!(
            e["message"]
                .as_str()
                .is_some_and(|m| m.contains("sort menu")),
            "The sort menu was not the failing step: {e}"
        );
        close(&mut c).await?;
    });
    case!(
        h,
        "Missing, expired or wrong sign-in stops every read tool",
        {
            for (scene, code) in [
                ("login-wall", "SESSION_REQUIRED"),
                ("account-mismatch", "ACCOUNT_MISMATCH"),
            ] {
                let env = one_account(h, scene)?;
                let mut c = env.spawn(&Opts::default()).await?;
                for (tool, args) in all_tools() {
                    let e = expect_code(&c, tool, args, code).await?;
                    ensure!(e["nextStep"].is_string(), "No nextStep for {tool}: {e}");
                }
                // ホームの本人確認だけで止まり、読み取りの URL へは進まない。
                let trace = env.trace("alice");
                ensure!(
                    navigations(&trace).iter().all(|u| u == HOME),
                    "A read went past the sign-in check: {:?}",
                    navigations(&trace)
                );
                read_only(&trace)?;
                no_guard(&env)?;
                close(&mut c).await?;
            }
            // プロファイルが無ければ、Chrome を起動せず、プロファイルも作らない。
            let env = h.env(&[("main", "alice")], Some("main"))?;
            let mut c = env.spawn(&Opts::default()).await?;
            for (tool, args) in all_tools() {
                let e = expect_code(&c, tool, args, "SESSION_REQUIRED").await?;
                ensure!(e["nextStep"].is_string());
            }
            ensure!(
                env.trace("alice").is_empty(),
                "Chrome started without a profile"
            );
            ensure!(
                !env.state.join("browser").exists(),
                "A read created a browser profile"
            );
            close(&mut c).await?;
        }
    );
}

fn accounts(h: &Arc<Harness>) {
    case!(
        h,
        "Read account selection: omitted, explicit, startup and invalid",
        {
            let env = h.env(&[("main", "alice"), ("other", "bobby")], Some("main"))?;
            env.scene("alice", "")?;
            env.scene("bobby", "")?;
            let mut c = env.spawn(&Opts::default()).await?;
            let v = call_ok(&c, "get_my_posts", json!({})).await?;
            ensure!(v["account"] == "main");
            let v = call_ok(&c, "get_my_posts", json!({"account":"other"})).await?;
            ensure!(v["account"] == "other");
            ensure!(
                navigations(&env.trace("alice")).last().map(String::as_str)
                    == Some("https://x.com/alice")
                    && navigations(&env.trace("bobby")).last().map(String::as_str)
                        == Some("https://x.com/bobby"),
                "A read used the wrong profile"
            );
            // 別のアカウントの cursor は断る。
            let first = call_ok(&c, "get_my_posts", json!({"limit":2})).await?;
            expect_code(
                &c,
                "get_my_posts",
                json!({"account":"other","cursor":first["nextCursor"]}),
                "INVALID_CURSOR",
            )
            .await?;
            expect_code(
                &c,
                "get_my_posts",
                json!({"account":"missing"}),
                "ACCOUNT_UNKNOWN",
            )
            .await?;
            close(&mut c).await?;
            // 起動時の指定は、既定より優先する。
            let env = h.env(&[("main", "alice"), ("other", "bobby")], Some("main"))?;
            env.scene("alice", "")?;
            env.scene("bobby", "")?;
            let opts = Opts {
                account_arg: Some("other"),
                ..Opts::default()
            };
            let mut c = env.spawn(&opts).await?;
            let v = call_ok(&c, "get_tweets", json!({"tweetIds":["502"]})).await?;
            ensure!(v["account"] == "other");
            ensure!(
                env.trace("alice").is_empty(),
                "The startup account was ignored"
            );
            close(&mut c).await?;
            // 既定が無く複数なら、省略は断る。不正な既定・不正なユーザー名は Chrome を起動しない。
            let env = h.env(&[("main", "alice"), ("other", "bobby")], None)?;
            let mut c = env.spawn(&Opts::default()).await?;
            expect_code(&c, "get_my_posts", json!({}), "ACCOUNT_REQUIRED").await?;
            close(&mut c).await?;
            let env = h.env(&[("main", "alice")], Some("gone"))?;
            let mut c = env.spawn(&Opts::default()).await?;
            expect_code(
                &c,
                "search_tweets",
                json!({"keyword":"x"}),
                "ACCOUNT_DEFAULT_INVALID",
            )
            .await?;
            close(&mut c).await?;
            let env = h.env(&[("bad", "bad name!")], Some("bad"))?;
            let mut c = env.spawn(&Opts::default()).await?;
            expect_code(&c, "get_following_feed", json!({}), "ACCOUNT_INVALID").await?;
            close(&mut c).await?;
        }
    );
    case!(
        h,
        "A default account changed during the run applies to the next read",
        {
            let env = h.env(&[("main", "alice"), ("other", "bobby")], Some("main"))?;
            env.scene("alice", "")?;
            env.scene("bobby", "")?;
            let opts = Opts {
                hooks: Some(json!({"mutate_default_after_first_read":"other"})),
                ..Opts::default()
            };
            let mut c = env.spawn(&opts).await?;
            let first = call_ok(&c, "get_my_posts", json!({})).await?;
            let second = call_ok(&c, "get_my_posts", json!({})).await?;
            ensure!(
                first["account"] == "main" && second["account"] == "other",
                "Unexpected accounts: {first} {second}"
            );
            close(&mut c).await?;
        }
    );
}

fn guard_and_cancel(h: &Arc<Harness>) {
    case!(
        h,
        "Reads work during a post cooldown and leave the guard untouched",
        {
            let env = one_account(h, "post-429")?;
            let opts = Opts {
                // レート制限の冷却（15分）が、全読み取りが終わるまで続くよう長くする
                guard_minute_ms: Some("60000"),
                ..Opts::default()
            };
            let mut c = env.spawn(&opts).await?;
            call_err(&c, "post_tweet", text_args("a post before the reads")).await?;
            let mut files = vec![];
            super::browser_post_cases::collect_files(&env.state.join("post-guard"), &mut files)?;
            let snapshot = |files: &[PathBuf]| -> Result<Vec<Vec<u8>>> {
                files.iter().map(|f| Ok(std::fs::read(f)?)).collect()
            };
            ensure!(!files.is_empty(), "The post left no guard state");
            let before = snapshot(&files)?;
            let clicks = post_clicks(&env.trace("alice"));
            for (tool, args) in all_tools() {
                call_ok(&c, tool, args).await?;
            }
            let mut after_files = vec![];
            super::browser_post_cases::collect_files(
                &env.state.join("post-guard"),
                &mut after_files,
            )?;
            ensure!(
                after_files == files && snapshot(&after_files)? == before,
                "A read changed the guard state"
            );
            ensure!(
                post_clicks(&env.trace("alice")) == clicks,
                "A read clicked the post button"
            );
            // 冷却は読み取りの後も続く。
            let e = call_err(&c, "post_tweet", text_args("a second post")).await?;
            ensure!(e["code"] == "POST_COOLDOWN", "Unexpected: {e}");
            close(&mut c).await?;
        }
    );
    case!(h, "Cancelling a read stops it and the next read works", {
        let env = one_account(h, "slow-home=3000")?;
        let result_path = env.dir.join("cancel-result.json");
        let opts = Opts {
            hooks: Some(json!({"result_path": path_str(&result_path)})),
            ..Opts::default()
        };
        let mut c = env.spawn(&opts).await?;
        let pending = c
            .start_request("tools/call", json!({"name":"get_my_posts","arguments":{}}))
            .await?;
        eventually("the page navigation", || {
            has_method(&env.trace("alice"), "Page.navigate")
        })
        .await?;
        c.cancel(pending.id).await?;
        eventually("the cancelled result", || result_path.exists()).await?;
        let code: Value = serde_json::from_slice(&std::fs::read(&result_path)?)?;
        ensure!(code["code"] == "BROWSER_CANCELLED", "Unexpected: {code}");
        read_only(&env.trace("alice"))?;
        drop(pending);
        env.scene("alice", "")?;
        let v = call_ok(&c, "get_my_posts", json!({})).await?;
        ids_are(&v, &ALL)?;
        close(&mut c).await?;
    });
}
