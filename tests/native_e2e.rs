mod native_suite_cases;
mod support;
use anyhow::{Context, ensure};
use serde_json::{Value, json};
use std::fs;
use support::{McpClient, Result, Suite};

// 旧設定（`twitterapi_io` 節）に残る秘密値。読まれず、応答・診断にも出ないことを確かめる。
const KEY: &str = "synthetic-native-api-key-never-display";
const COOKIE: &str = "synthetic-native-cookie-never-display";

async fn call(client: &McpClient, name: &str, args: Value, failure: bool) -> Result<Value> {
    let raw = match client.call_tool(name, args).await {
        Ok(raw) => raw,
        Err(error) if failure && error.to_string().contains("JSON-RPC error -32602") => {
            return Ok(json!({"error":{"code":"MCP_INVALID_PARAMS"}}));
        }
        Err(error) => return Err(error),
    };
    let serialized = raw.to_string();
    ensure!(
        !serialized.contains(KEY) && !serialized.contains(COOKIE),
        "Response exposed synthetic credentials"
    );
    if raw.get("error").is_some() {
        ensure!(
            failure && raw["error"]["code"] == -32602,
            "Unexpected MCP protocol error"
        );
        return Ok(json!({"error":{"code":"MCP_INVALID_PARAMS"}}));
    }
    let data = raw
        .get("structuredContent")
        .cloned()
        .or_else(|| {
            raw["content"]
                .as_array()?
                .iter()
                .find_map(|v| serde_json::from_str(v["text"].as_str()?).ok())
        })
        .unwrap_or_else(|| json!({"error":{"code":"MCP_INVALID_PARAMS"}}));
    ensure!(
        raw["isError"].as_bool().unwrap_or(false) == failure,
        "Unexpected tool status: {data}"
    );
    if failure {
        ensure!(data["error"]["code"].is_string(), "Missing error code");
    }
    Ok(data)
}

#[tokio::test]
async fn native_stdio_contract() -> Result<()> {
    let mut suite = Suite::new("PLUMIVOX_NATIVE_E2E_OUTPUT_DIR", "native")?;
    suite.add_secret(KEY.into());
    suite.add_secret(COOKIE.into());
    let config = json!({"twitterapi_io":{"posting":{"user_name":"Poster","api_key":KEY,"proxy":"http://127.0.0.1:8888","login_cookies":COOKIE},"reading":{"user_name":"Reader","api_key":KEY}}});
    let initial = config.to_string();
    let secrets = suite.output().join("synthetic-secrets.json");
    fs::write(&secrets, &initial)?;
    let mut client = McpClient::spawn(&[
        secrets.display().to_string(),
        suite.output().join("auth-state").display().to_string(),
    ])
    .await?;
    macro_rules! case { ($name:expr,$body:block) => {{ let result:Result<()> = async $body.await; suite.record($name,result); }}; }
    macro_rules! call {
        ($name:expr,$args:expr) => {
            call(&client, $name, $args, false).await?
        };
        ($name:expr,$args:expr,$fail:expr) => {
            call(&client, $name, $args, $fail).await?
        };
    }
    case!(
        "Evidence path containment distinguishes dot-prefixed children",
        { native_suite_cases::containment(suite.output()) }
    );
    case!("MCP discovery", {
        let tools = client.request("tools/list", json!({})).await?;
        let mut names = tools["tools"]
            .as_array()
            .unwrap()
            .iter()
            .map(|t| t["name"].as_str().unwrap())
            .collect::<Vec<_>>();
        names.sort();
        ensure!(
            names
                == vec![
                    "browser_action",
                    "browser_snapshot",
                    "check_session",
                    "get_following_feed",
                    "get_my_posts",
                    "get_tweets",
                    "list_accounts",
                    "post_tweet",
                    "search_tweets"
                ]
        );
        Ok(())
    });
    case!("Account metadata without secrets", {
        let v = call!("list_accounts", json!({}));
        ensure!(v["accounts"].as_array().unwrap().len() == 2);
        let r = v["accounts"]
            .as_array()
            .unwrap()
            .iter()
            .find(|a| a["account"] == "reading")
            .unwrap();
        // ブラウザのプロファイルが無いので未設定。旧方式の欄は出さない。
        ensure!(r["postConfigured"] == false && r["browserProfile"] == "missing");
        for retired in [
            "readConfigured",
            "loginConfigured",
            "proxyMode",
            "sessionSource",
            "sessionAcquiredAt",
        ] {
            ensure!(r.get(retired).is_none(), "{retired} is still listed");
        }
        Ok(())
    });
    case!(
        "List accounts preserves order, filters metadata and rereads the configuration",
        {
            fs::write(&secrets,json!({"twitterapi_io":{"reading":config["twitterapi_io"]["reading"],"ignored":17,"default_account":{},"array":[],"posting":config["twitterapi_io"]["posting"]}}).to_string())?;
            let checked:Result<()> = async {let data=call!("list_accounts",json!({}));ensure!(data["accounts"].as_array().unwrap().iter().map(|v|v["account"].as_str().unwrap()).collect::<Vec<_>>()==["reading","posting"]);ensure!(data["accounts"].as_array().unwrap().iter().all(|v|v["isDefault"]==false));
        for account in ["ignored","array","default_account"] {ensure!(call!("get_tweets",json!({"account":account,"tweetIds":["502"]}),true)["error"]["code"]=="ACCOUNT_UNKNOWN");}
        ensure!(call!("get_tweets",json!({"tweetIds":["502"]}),true)["error"]["code"]=="ACCOUNT_DEFAULT_INVALID");
        fs::write(&secrets,json!({"twitterapi_io":{"ignored":false,"reading":config["twitterapi_io"]["reading"],"array":[]}}).to_string())?;
        let data=call!("list_accounts",json!({}));ensure!(data["accounts"].as_array().unwrap().len()==1 && data["accounts"][0]["account"]=="reading" && data["accounts"][0]["isDefault"]==true);
        Ok(())}.await;
            fs::write(&secrets, &initial)?;
            checked?;
            ensure!(
                call!("list_accounts", json!({}))["accounts"]
                    .as_array()
                    .unwrap()
                    .iter()
                    .map(|v| v["account"].as_str().unwrap())
                    .collect::<Vec<_>>()
                    == ["posting", "reading"]
            );
            Ok(())
        }
    );
    for (name, tool, args, code) in [
        (
            "Ambiguous account rejected",
            "search_tweets",
            json!({"keyword":"needle"}),
            "ACCOUNT_REQUIRED",
        ),
        (
            "Unknown account rejected",
            "get_tweets",
            json!({"account":"missing","tweetIds":["502"]}),
            "ACCOUNT_UNKNOWN",
        ),
    ] {
        case!(name, {
            ensure!(call!(tool, args, true)["error"]["code"] == code);
            Ok(())
        });
    }
    // 空配列の拒否は入力の境界の検査なので native で維持する。
    for ids in [json!([])] {
        case!(format!("Invalid lookup IDs {ids}"), {
            call!(
                "get_tweets",
                json!({"account":"reading","tweetIds":ids}),
                true
            );
            Ok(())
        });
    }
    // 空白のみの本文も入力の境界の検査なので native で維持する。
    for text in [String::from(" ")] {
        case!(
            format!("Invalid post text length {}", text.chars().count()),
            {
                call!("post_tweet", json!({"account":"posting","text":text}), true);
                Ok(())
            }
        );
    }
    for (name, value, invalid) in [
        (
            "Default account reread and explicit selection retained",
            json!({"twitterapi_io":{"posting":config["twitterapi_io"]["posting"],"reading":config["twitterapi_io"]["reading"],"default_account":"posting"}}),
            false,
        ),
        (
            "Invalid default does not silently select another account",
            json!({"twitterapi_io":{"posting":config["twitterapi_io"]["posting"],"reading":config["twitterapi_io"]["reading"],"default_account":"missing"}}),
            true,
        ),
    ] {
        case!(name, {
            fs::write(&secrets, value.to_string())?;
            let checked: Result<()> = async {
                if invalid {
                    let data = call!("search_tweets", json!({"keyword":"needle"}), true);
                    ensure!(data["error"]["code"] == "ACCOUNT_DEFAULT_INVALID");
                } else {
                    // 既定の再読込は一覧の isDefault で確かめる。
                    let data = call!("list_accounts", json!({}));
                    let defaults = data["accounts"]
                        .as_array()
                        .unwrap()
                        .iter()
                        .filter(|a| a["isDefault"] == true)
                        .map(|a| a["account"].clone())
                        .collect::<Vec<_>>();
                    ensure!(defaults == vec![json!("posting")]);
                }
                Ok(())
            }
            .await;
            fs::write(&secrets, &initial)?;
            checked
        });
    }
    case!("Unreadable selected configuration does not fall back", {
        fs::write(&secrets, "{invalid synthetic JSON")?;
        let r = call(
            &client,
            "get_tweets",
            json!({"account":"reading","tweetIds":["502"]}),
            true,
        )
        .await;
        fs::write(&secrets, &initial)?;
        // 失敗の有無だけでなく、別の設定へ切り替えず読込み不能として返すことまで確かめる。
        ensure!(r?["error"]["code"] == "CONFIG_UNAVAILABLE");
        Ok(())
    });
    // closeでstderr readerのEOFまで回収してから、末尾を含む診断を検査する。
    let shutdown = client.close().await;
    let diagnostics = client.stderr();
    let mut transport_diagnostics = Vec::new();
    case!("Sanitized diagnostics and transport shutdown", {
        let mut transport_failures = Vec::new();
        for (mode, expected_error) in [
            ("--stderr-after-eof", None),
            (
                "--stdout-invalid-after-eof",
                Some("Cannot read native MCP stdout"),
            ),
            (
                "--stdout-nonmcp-after-eof",
                Some("Native MCP wrote an invalid JSON-RPC message"),
            ),
            (
                "--stdout-unknown-id-after-eof",
                Some("Native MCP wrote an unexpected response ID"),
            ),
            (
                "--stderr-hold-after-eof",
                Some("Native MCP stderr EOF collection timed out"),
            ),
        ] {
            let mut terminal_stderr = String::new();
            let mut terminal_error = None;
            let result: Result<()> = async {
                // spawnはinitialize完了まで待つ。起動失敗を終了時の拒否の代用にしない。
                let mut transport = McpClient::spawn(&[
                    secrets.display().to_string(),
                    suite
                        .output()
                        .join(mode.trim_start_matches('-'))
                        .display()
                        .to_string(),
                    mode.into(),
                ])
                .await
                .context("Transport fixture initialization failed")?;
                let closed = transport.close().await;
                terminal_stderr = transport.stderr();
                ensure!(
                    !terminal_stderr.contains(KEY) && !terminal_stderr.contains(COOKIE),
                    "Transport diagnostics exposed synthetic credentials"
                );
                match expected_error {
                    None => {
                        closed?;
                        ensure!(
                            terminal_stderr.contains("synthetic-transport-tail"),
                            "stderr emitted after stdin EOF was not collected"
                        );
                    }
                    Some(reason) => {
                        let error = closed
                            .err()
                            .context("Invalid transport shutdown was accepted")?;
                        let message = format!("{error:#}");
                        terminal_error = Some(message.clone());
                        ensure!(
                            message.contains(reason),
                            "Wrong transport shutdown failure: {message}"
                        );
                    }
                }
                Ok(())
            }
            .await;
            let passed = result.is_ok();
            if let Err(error) = result {
                transport_failures.push(format!("{mode}: {error:#}"));
            }
            transport_diagnostics.push(json!({"mode":mode,"passed":passed,"stderr":terminal_stderr,"closeError":terminal_error}));
        }
        ensure!(
            transport_failures.is_empty(),
            "{}",
            transport_failures.join("; ")
        );
        ensure!(!diagnostics.contains(KEY) && !diagnostics.contains(COOKIE));
        shutdown?;
        // 設定ファイルは読むだけで、書き換えない。
        ensure!(fs::read_to_string(&secrets)? == initial);
        Ok(())
    });
    suite.write_json(
        "diagnostics.json",
        &json!({"stderr":diagnostics,"transport":transport_diagnostics}),
    )?;
    suite.finish()
}
