//! 投稿の結果判定（純粋関数）。判定元は `CreateTweet` の応答。
//!
//! - 成功: 2xx で `data.create_tweet.tweet_results.result.rest_id` が数字（`tweet.rest_id` の包みも読む）。
//!   または、本文が読めない 2xx の後に、自分の `/status/<数字>` を含むトースト（`confirmedBy: "toast"`）。
//!   ID が数字なら `errors[]` が併存していても成功とする（ID が確認できた投稿を失敗にしない）。
//! - 拒否: 2xx で `errors[]` がある（`API_REJECTED`）。4xx（`API_HTTP_ERROR`）。どちらも `xRejected: true`。
//! - 不明（`POST_UNCERTAIN`）: 5xx、読み込み失敗、応答なし、要求が見えない、2xx で ID も `errors[]` も無い・本文が読めない。
//!
//! 結果は固定の英語の文面と固定の欄だけで作り、X の文面・本文・ヘッダーは出さない。

use serde_json::{Value, json};

use crate::api_rejection;
use crate::browser::network::Observation;
use crate::error::AppError;

/// 判定の結果
#[derive(Debug, Clone, PartialEq)]
pub enum Verdict {
    /// 投稿が作られたと ID で確認できた
    Posted {
        tweet_id: String,
        confirmed_by: ConfirmedBy,
    },
    /// 投稿は作られたが、投稿者が設定のユーザー名と違う（別のアカウントで投稿された）
    WrongAuthor { tweet_id: String },
    /// X が拒否した（応答の状態と、読めたときの本文）
    Rejected {
        http_status: u16,
        body: Option<Value>,
    },
    /// 成否が分からない
    Uncertain(Uncertain),
}

/// 成功を確認した元
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ConfirmedBy {
    Response,
    Toast,
}

impl ConfirmedBy {
    pub fn as_str(self) -> &'static str {
        match self {
            ConfirmedBy::Response => "response",
            ConfirmedBy::Toast => "toast",
        }
    }
}

/// 成否が分からない理由（応答には出さない。診断・試験用）
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Uncertain {
    /// クリックしたのに `CreateTweet` の要求が見えない
    NoRequest,
    /// 要求は出たが、時間内に応答が終わらなかった
    NoResponse,
    /// 読み込みが失敗した（通信断など）
    LoadFailed,
    /// 5xx
    ServerError,
    /// 2xx だが ID も `errors[]` も無い
    NoPostId,
    /// 2xx だが本文が読めず、トーストでも確認できない
    Unreadable,
    /// 想定外の HTTP 状態（1xx・3xx）
    UnexpectedStatus,
}

fn numeric(s: &str) -> bool {
    !s.is_empty() && s.len() <= 30 && s.bytes().all(|b| b.is_ascii_digit())
}

/// `CreateTweet` の応答本文から投稿の ID を取り出す（数字でなければ `None`）
pub fn created_tweet_id(body: &Value) -> Option<String> {
    let result = &body["data"]["create_tweet"]["tweet_results"]["result"];
    [&result["rest_id"], &result["tweet"]["rest_id"]]
        .into_iter()
        .filter_map(Value::as_str)
        .find(|id| numeric(id))
        .map(str::to_string)
}

/// `CreateTweet` の応答本文から、作られた投稿の投稿者のユーザー名を取り出す。
/// 読む場所: `core.user_results.result.legacy.screen_name`・`core.user_results.result.core.screen_name`・
/// `core.screen_name`（`tweet` の包みの中も読む）。どれも無ければ `None`
pub fn created_tweet_author(body: &Value) -> Option<String> {
    let result = &body["data"]["create_tweet"]["tweet_results"]["result"];
    [result, &result["tweet"]]
        .into_iter()
        .flat_map(|tweet| {
            let core = &tweet["core"];
            let user = &core["user_results"]["result"];
            [
                &user["legacy"]["screen_name"],
                &user["core"]["screen_name"],
                &core["screen_name"],
            ]
        })
        .filter_map(Value::as_str)
        .find(|name| !name.is_empty())
        .map(str::to_string)
}

fn has_errors(body: &Value) -> bool {
    body["errors"].as_array().is_some_and(|e| !e.is_empty())
}

/// 結果を判定する。
/// - `requested`: クリックの後に `CreateTweet` の要求が見えたか
/// - `observation`: 終わった `CreateTweet` の観測（時間内に終わらなければ `None`）
/// - `toast_id`: 本文が読めないときの予備確認（自分の `/status/<数字>` を含むトーストの ID）
/// - `user_name`: 設定のユーザー名。応答の投稿者が取れて違えば `WrongAuthor`（取れなければ今までの判定）
pub fn judge(
    requested: bool,
    observation: Option<&Observation>,
    toast_id: Option<&str>,
    user_name: &str,
) -> Verdict {
    let Some(obs) = observation else {
        return Verdict::Uncertain(if requested {
            Uncertain::NoResponse
        } else {
            Uncertain::NoRequest
        });
    };
    if obs.failed {
        return Verdict::Uncertain(Uncertain::LoadFailed);
    }
    match obs.status {
        Some(status @ 200..=299) => match &obs.body {
            Some(body) => {
                if let Some(tweet_id) = created_tweet_id(body) {
                    if created_tweet_author(body)
                        .is_some_and(|author| !author.eq_ignore_ascii_case(user_name))
                    {
                        return Verdict::WrongAuthor { tweet_id };
                    }
                    Verdict::Posted {
                        tweet_id,
                        confirmed_by: ConfirmedBy::Response,
                    }
                } else if has_errors(body) {
                    Verdict::Rejected {
                        http_status: status,
                        body: Some(body.clone()),
                    }
                } else {
                    Verdict::Uncertain(Uncertain::NoPostId)
                }
            }
            None => match toast_id.filter(|id| numeric(id)) {
                Some(id) => Verdict::Posted {
                    tweet_id: id.to_string(),
                    confirmed_by: ConfirmedBy::Toast,
                },
                None => Verdict::Uncertain(Uncertain::Unreadable),
            },
        },
        Some(status @ 400..=499) => Verdict::Rejected {
            http_status: status,
            body: obs.body.clone(),
        },
        Some(500..=599) => Verdict::Uncertain(Uncertain::ServerError),
        _ => Verdict::Uncertain(Uncertain::UnexpectedStatus),
    }
}

/// トーストなどのリンクのパスから、`user_name` の投稿の ID を取り出す（`/<user>/status/<数字>`。大文字小文字は区別しない）
pub fn status_id_from_path(path: &str, user_name: &str) -> Option<String> {
    let mut parts = path.trim_matches('/').split('/');
    let user = parts.next()?;
    if !user.eq_ignore_ascii_case(user_name) || parts.next()? != "status" {
        return None;
    }
    let id = parts.next()?;
    (numeric(id) && parts.next().is_none()).then(|| id.to_string())
}

/// 固定の説明つきの失敗を作る（`stage`・`postAttempted`・`uploadAttempts` と、投稿作成後なら `nextStep` を付ける）
pub fn failure(
    code: &str,
    message: &str,
    stage: &str,
    attempted: bool,
    uploads: usize,
    extra: Value,
) -> AppError {
    let mut error = AppError::new(code, message);
    let mut details = if extra.is_object() { extra } else { json!({}) };
    details["stage"] = json!(stage);
    details["postAttempted"] = json!(attempted);
    details["uploadAttempts"] = json!(uploads);
    if attempted && let Some(step) = api_rejection::post_creation_next_step(code, &details) {
        details["nextStep"] = json!(step);
    }
    error.details = details;
    error
}

/// 判定を MCP の結果（成功の値か、固定の欄つきの失敗）に直す。`uploads` は送った画像の枚数
pub fn into_result(verdict: Verdict, weighted: usize, uploads: usize) -> Result<Value, AppError> {
    match verdict {
        Verdict::Posted {
            tweet_id,
            confirmed_by,
        } => Ok(json!({
            "tweetId": tweet_id,
            "url": format!("https://x.com/i/status/{tweet_id}"),
            "weightedLength": weighted,
            "confirmedBy": confirmed_by.as_str(),
        })),
        Verdict::WrongAuthor { tweet_id } => Err(wrong_author(&tweet_id, uploads)),
        Verdict::Rejected { http_status, body } => {
            let (code, message) = if (200..300).contains(&http_status) {
                (
                    "API_REJECTED",
                    "X rejected the post. It was not resent automatically.",
                )
            } else {
                (
                    "API_HTTP_ERROR",
                    "X did not accept the post request. It was not resent automatically.",
                )
            };
            Err(failure(
                code,
                message,
                "post_creation",
                true,
                uploads,
                api_rejection::x_details(http_status, body.as_ref()),
            ))
        }
        Verdict::Uncertain(_) => Err(uncertain(uploads)),
    }
}

/// 作られた投稿の投稿者が設定のアカウントと違ったときの失敗。投稿は済んでいる（`postAttempted: true`）ので、
/// 投稿 ID を返して AI が削除を判断できるようにする（成功にはしない）
fn wrong_author(tweet_id: &str, uploads: usize) -> AppError {
    failure(
        "ACCOUNT_MISMATCH",
        "The post was created, but by a different X account than the configured one. It was not resent automatically.",
        "post_creation",
        true,
        uploads,
        json!({
            "tweetId": tweet_id,
            "url": format!("https://x.com/i/status/{tweet_id}"),
            "nextStep": "Tell the user the post was published under a different X account and give the tweetId; the user decides whether to delete it. Do not call post_tweet again until the sign-in is fixed.",
        }),
    )
}

/// クリックの後に成否が分からないときの失敗（再送しない）
pub fn uncertain(uploads: usize) -> AppError {
    failure(
        "POST_UNCERTAIN",
        "Whether the post succeeded is unknown because no post ID was confirmed. It was not resent automatically.",
        "post_creation",
        true,
        uploads,
        json!({}),
    )
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::browser::network::RequestKind;
    use std::time::Instant;

    fn obs(status: Option<u16>, body: Option<Value>, failed: bool) -> Observation {
        Observation {
            request_id: "r".into(),
            kind: RequestKind::Graphql,
            operation: "CreateTweet".into(),
            status,
            body,
            body_issue: None,
            failed,
            requested_at: Instant::now(),
            wall_time: None,
        }
    }

    const USER: &str = "alice";

    fn created(id: &str) -> Value {
        json!({"data":{"create_tweet":{"tweet_results":{"result":{"rest_id":id}}}}})
    }

    #[test]
    fn a_post_by_another_author_is_account_mismatch_with_the_id() {
        let by = |core: Value| {
            obs(
                Some(200),
                Some(json!({"data":{"create_tweet":{"tweet_results":{"result":
                    {"rest_id":"55","core":core}}}}})),
                false,
            )
        };
        let other = [
            json!({"user_results":{"result":{"legacy":{"screen_name":"Bob"}}}}),
            json!({"user_results":{"result":{"core":{"screen_name":"Bob"}}}}),
            json!({"screen_name":"Bob"}),
        ];
        for core in other {
            let verdict = judge(true, Some(&by(core)), None, USER);
            assert_eq!(
                verdict,
                Verdict::WrongAuthor {
                    tweet_id: "55".into()
                }
            );
            let error = into_result(verdict, 1, 2).unwrap_err();
            assert_eq!(error.code, "ACCOUNT_MISMATCH");
            assert_eq!(error.details["postAttempted"], true);
            assert_eq!(error.details["tweetId"], "55");
            assert_eq!(error.details["uploadAttempts"], 2);
            assert!(error.details["nextStep"].is_string());
        }
        // 同じユーザー名（大文字小文字違い）・投稿者が取れない応答は、今までどおり成功
        let same = json!({"user_results":{"result":{"legacy":{"screen_name":"ALICE"}}}});
        assert!(matches!(
            judge(true, Some(&by(same)), None, USER),
            Verdict::Posted { .. }
        ));
        assert!(matches!(
            judge(true, Some(&by(json!({}))), None, USER),
            Verdict::Posted { .. }
        ));
    }

    #[test]
    fn success_needs_a_numeric_id() {
        let ok = obs(Some(200), Some(created("123")), false);
        assert_eq!(
            judge(true, Some(&ok), None, USER),
            Verdict::Posted {
                tweet_id: "123".into(),
                confirmed_by: ConfirmedBy::Response
            }
        );
        let wrapped = obs(
            Some(200),
            Some(
                json!({"data":{"create_tweet":{"tweet_results":{"result":{"tweet":{"rest_id":"9"}}}}}}),
            ),
            false,
        );
        assert!(matches!(
            judge(true, Some(&wrapped), None, USER),
            Verdict::Posted { .. }
        ));
        for id in ["", "12a", "abc"] {
            let bad = obs(Some(200), Some(created(id)), false);
            assert_eq!(
                judge(true, Some(&bad), None, USER),
                Verdict::Uncertain(Uncertain::NoPostId),
                "{id}"
            );
        }
        // ID が数字なら errors[] が併存しても成功
        let both = obs(
            Some(200),
            Some(json!({"errors":[{"code":344}],"data":created("5")["data"].clone()})),
            false,
        );
        assert!(matches!(
            judge(true, Some(&both), None, USER),
            Verdict::Posted { .. }
        ));
    }

    #[test]
    fn rejections_are_x_rejected_and_use_numeric_codes_only() {
        let rejected = obs(
            Some(200),
            Some(json!({"errors":[{"code":226,"message":"secret text"}]})),
            false,
        );
        let result = into_result(judge(true, Some(&rejected), None, USER), 5, 0).unwrap_err();
        assert_eq!(result.code, "API_REJECTED");
        assert_eq!(
            result.details["rejectionReasons"],
            json!(["automation_suspected"])
        );
        assert_eq!(result.details["xErrorCode"], 226);
        assert_eq!(result.details["xHttpStatus"], 200);
        assert_eq!(result.details["xRejected"], true);
        assert_eq!(result.details["postAttempted"], true);
        assert_eq!(result.details["stage"], "post_creation");
        assert!(result.details["nextStep"].is_string());
        assert!(!result.value().to_string().contains("secret text"));

        let limited = obs(Some(429), None, false);
        let result = into_result(judge(true, Some(&limited), None, USER), 5, 0).unwrap_err();
        assert_eq!(result.code, "API_HTTP_ERROR");
        assert_eq!(result.details["rejectionReasons"], json!(["rate_limit"]));
        assert_eq!(result.details["xRejected"], true);
    }

    #[test]
    fn unknown_results_are_post_uncertain() {
        let cases = [
            (true, Some(obs(Some(503), None, false)), None),
            (true, Some(obs(None, None, true)), None),
            (
                true,
                Some(obs(Some(200), Some(json!({"data":{}})), false)),
                None,
            ),
            (true, Some(obs(Some(200), None, false)), None),
            (true, None, None),
            (false, None, None),
            (true, Some(obs(Some(200), None, false)), Some("abc")),
        ];
        for (requested, observation, toast) in cases {
            let verdict = judge(requested, observation.as_ref(), toast, USER);
            assert!(matches!(verdict, Verdict::Uncertain(_)), "{verdict:?}");
            let error = into_result(verdict, 1, 0).unwrap_err();
            assert_eq!(error.code, "POST_UNCERTAIN");
            assert_eq!(error.details["postAttempted"], true);
        }
    }

    #[test]
    fn toast_confirms_only_when_the_body_is_unreadable() {
        let unreadable = obs(Some(200), None, false);
        assert_eq!(
            judge(true, Some(&unreadable), Some("77"), USER),
            Verdict::Posted {
                tweet_id: "77".into(),
                confirmed_by: ConfirmedBy::Toast
            }
        );
        // 本文が読めて ID が無いときは、トーストがあっても成功にしない
        let empty = obs(Some(200), Some(json!({"data":{}})), false);
        assert!(matches!(
            judge(true, Some(&empty), Some("77"), USER),
            Verdict::Uncertain(Uncertain::NoPostId)
        ));
    }
}
