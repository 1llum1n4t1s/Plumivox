//! 投稿の結果判定（純粋関数）。判定元は `POST_OPERATIONS`（`CreateTweet` と長文の投稿）の応答。
//!
//! - 成功: 2xx で `data.create_tweet`（長文は `data.notetweet_create`）の `tweet_results.result.rest_id` が数字（`tweet.rest_id` の包みも読む）。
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

/// 投稿を作る GraphQL の操作名。`CreateTweet` 以外は、X の新しい画面が投稿の作成として扱う名前
pub const POST_OPERATIONS: &[&str] = &[
    "CreateTweet",
    "CreateNoteTweet",
    "createTweetNoteTweetMutation",
];

/// 作られた投稿の入れ物（`tweet_results.result`）。長文（加重 280 文字超）の応答は `notetweet_create` に入る
fn created_result(body: &Value) -> Option<&Value> {
    ["create_tweet", "notetweet_create"]
        .iter()
        .map(|field| &body["data"][field]["tweet_results"]["result"])
        .find(|result| result.is_object())
}

/// 作られた投稿の入れ物から投稿の ID を取り出す（数字でなければ `None`）
fn created_tweet_id(result: &Value) -> Option<String> {
    [&result["rest_id"], &result["tweet"]["rest_id"]]
        .into_iter()
        .filter_map(Value::as_str)
        .find(|id| numeric(id))
        .map(str::to_string)
}

/// 作られた投稿の入れ物から、投稿者のユーザー名を取り出す。
/// 読む場所: `core.user_results.result.legacy.screen_name`・`core.user_results.result.core.screen_name`・
/// `core.screen_name`（`tweet` の包みの中も読む）。どれも無ければ `None`
fn created_tweet_author(result: &Value) -> Option<String> {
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
                let result = created_result(body);
                if let Some((result, tweet_id)) =
                    result.and_then(|r| created_tweet_id(r).map(|id| (r, id)))
                {
                    if created_tweet_author(result)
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
            continuation: None,
            failed,
            overlapped: None,
            requested_at: Instant::now(),
            wall_time: None,
        }
    }

    const USER: &str = "alice";

    fn created(id: &str) -> Value {
        json!({"data":{"create_tweet":{"tweet_results":{"result":{"rest_id":id}}}}})
    }

    fn by(core: Value) -> Observation {
        obs(
            Some(200),
            Some(json!({"data":{"create_tweet":{"tweet_results":{"result":
                {"rest_id":"55","core":core}}}}})),
            false,
        )
    }

    mod judge {
        use super::*;

        fn posted(id: &str) -> Verdict {
            Verdict::Posted {
                tweet_id: id.into(),
                confirmed_by: ConfirmedBy::Response,
            }
        }

        #[test]
        fn a_created_post_with_a_numeric_id() {
            let ok = obs(Some(200), Some(created("123")), false);
            assert_eq!(judge(true, Some(&ok), None, USER), posted("123"));
        }

        /// 長文の投稿の応答（`author` の投稿）
        fn long_post(author: &str) -> Observation {
            let created = json!({"tweet_results":{"result":{"rest_id":"55",
                "core":{"user_results":{"result":{"core":{"screen_name":author}}}}}}});
            obs(
                Some(200),
                Some(json!({"data":{"notetweet_create": created}})),
                false,
            )
        }

        #[test]
        fn a_long_post_by_the_same_author() {
            assert_eq!(
                judge(true, Some(&long_post("Alice")), None, USER),
                posted("55")
            );
        }

        #[test]
        fn a_long_post_by_another_author() {
            assert!(matches!(
                judge(true, Some(&long_post("bob")), None, USER),
                Verdict::WrongAuthor { .. }
            ));
        }

        #[test]
        fn an_id_wrapped_in_a_tweet_object() {
            let wrapped = obs(
                Some(200),
                Some(
                    json!({"data":{"create_tweet":{"tweet_results":{"result":{"tweet":{"rest_id":"9"}}}}}}),
                ),
                false,
            );
            assert_eq!(judge(true, Some(&wrapped), None, USER), posted("9"));
        }

        #[test]
        fn errors_next_to_a_numeric_id_are_still_a_success() {
            let both = obs(
                Some(200),
                Some(json!({"errors":[{"code":344}],"data":created("5")["data"].clone()})),
                false,
            );
            assert_eq!(judge(true, Some(&both), None, USER), posted("5"));
        }

        #[test]
        fn the_last_2xx_status_299() {
            let ok = obs(Some(299), Some(created("123")), false);
            assert_eq!(judge(true, Some(&ok), None, USER), posted("123"));
        }

        #[test]
        fn an_empty_id() {
            let bad = obs(Some(200), Some(created("")), false);
            assert_eq!(
                judge(true, Some(&bad), None, USER),
                Verdict::Uncertain(Uncertain::NoPostId)
            );
        }

        #[test]
        fn an_id_with_a_letter() {
            let bad = obs(Some(200), Some(created("12a")), false);
            assert_eq!(
                judge(true, Some(&bad), None, USER),
                Verdict::Uncertain(Uncertain::NoPostId)
            );
        }

        #[test]
        fn an_id_longer_than_30_digits() {
            let bad = obs(Some(200), Some(created(&"1".repeat(31))), false);
            assert_eq!(
                judge(true, Some(&bad), None, USER),
                Verdict::Uncertain(Uncertain::NoPostId)
            );
        }

        #[test]
        fn a_body_with_neither_an_id_nor_errors() {
            let empty = obs(Some(200), Some(json!({"data":{}})), false);
            assert_eq!(
                judge(true, Some(&empty), None, USER),
                Verdict::Uncertain(Uncertain::NoPostId)
            );
        }

        #[test]
        fn a_body_with_an_empty_errors_array() {
            let empty = obs(Some(200), Some(json!({"errors":[]})), false);
            assert_eq!(
                judge(true, Some(&empty), None, USER),
                Verdict::Uncertain(Uncertain::NoPostId)
            );
        }

        #[test]
        fn a_2xx_body_with_errors_and_no_id_is_rejected_with_the_body() {
            let body = json!({"errors":[{"code":226}]});
            let rejected = obs(Some(200), Some(body.clone()), false);
            assert_eq!(
                judge(true, Some(&rejected), None, USER),
                Verdict::Rejected {
                    http_status: 200,
                    body: Some(body)
                }
            );
        }

        #[test]
        fn a_4xx_status_is_rejected_with_its_body() {
            let body = json!({"errors":[{"code":344}]});
            let limited = obs(Some(429), Some(body.clone()), false);
            assert_eq!(
                judge(true, Some(&limited), None, USER),
                Verdict::Rejected {
                    http_status: 429,
                    body: Some(body)
                }
            );
        }

        #[test]
        fn the_first_4xx_status_400_without_a_body() {
            let bad = obs(Some(400), None, false);
            assert_eq!(
                judge(true, Some(&bad), None, USER),
                Verdict::Rejected {
                    http_status: 400,
                    body: None
                }
            );
        }

        #[test]
        fn a_5xx_status() {
            let down = obs(Some(503), None, false);
            assert_eq!(
                judge(true, Some(&down), None, USER),
                Verdict::Uncertain(Uncertain::ServerError)
            );
        }

        #[test]
        fn a_redirect_status() {
            let moved = obs(Some(302), None, false);
            assert_eq!(
                judge(true, Some(&moved), None, USER),
                Verdict::Uncertain(Uncertain::UnexpectedStatus)
            );
        }

        #[test]
        fn a_response_without_a_status() {
            let none = obs(None, None, false);
            assert_eq!(
                judge(true, Some(&none), None, USER),
                Verdict::Uncertain(Uncertain::UnexpectedStatus)
            );
        }

        #[test]
        fn a_failed_load() {
            let failed = obs(None, None, true);
            assert_eq!(
                judge(true, Some(&failed), None, USER),
                Verdict::Uncertain(Uncertain::LoadFailed)
            );
        }

        #[test]
        fn no_response_after_a_request() {
            assert_eq!(
                judge(true, None, None, USER),
                Verdict::Uncertain(Uncertain::NoResponse)
            );
        }

        #[test]
        fn no_request_seen() {
            assert_eq!(
                judge(false, None, None, USER),
                Verdict::Uncertain(Uncertain::NoRequest)
            );
        }

        #[test]
        fn an_unreadable_body_with_a_numeric_toast_id() {
            let unreadable = obs(Some(200), None, false);
            assert_eq!(
                judge(true, Some(&unreadable), Some("77"), USER),
                Verdict::Posted {
                    tweet_id: "77".into(),
                    confirmed_by: ConfirmedBy::Toast
                }
            );
        }

        #[test]
        fn an_unreadable_body_with_a_non_numeric_toast_id() {
            let unreadable = obs(Some(200), None, false);
            assert_eq!(
                judge(true, Some(&unreadable), Some("abc"), USER),
                Verdict::Uncertain(Uncertain::Unreadable)
            );
        }

        #[test]
        fn an_unreadable_body_without_a_toast() {
            let unreadable = obs(Some(200), None, false);
            assert_eq!(
                judge(true, Some(&unreadable), None, USER),
                Verdict::Uncertain(Uncertain::Unreadable)
            );
        }

        #[test]
        fn a_toast_does_not_confirm_a_readable_body_without_an_id() {
            let empty = obs(Some(200), Some(json!({"data":{}})), false);
            assert_eq!(
                judge(true, Some(&empty), Some("77"), USER),
                Verdict::Uncertain(Uncertain::NoPostId)
            );
        }

        #[test]
        fn an_author_in_the_legacy_screen_name_that_differs() {
            let other = by(json!({"user_results":{"result":{"legacy":{"screen_name":"Bob"}}}}));
            assert_eq!(
                judge(true, Some(&other), None, USER),
                Verdict::WrongAuthor {
                    tweet_id: "55".into()
                }
            );
        }

        #[test]
        fn an_author_in_the_core_screen_name_that_differs() {
            let other = by(json!({"user_results":{"result":{"core":{"screen_name":"Bob"}}}}));
            assert_eq!(
                judge(true, Some(&other), None, USER),
                Verdict::WrongAuthor {
                    tweet_id: "55".into()
                }
            );
        }

        #[test]
        fn an_author_in_the_old_core_layout_that_differs() {
            let other = by(json!({"screen_name":"Bob"}));
            assert_eq!(
                judge(true, Some(&other), None, USER),
                Verdict::WrongAuthor {
                    tweet_id: "55".into()
                }
            );
        }

        #[test]
        fn the_same_author_in_another_letter_case() {
            let same = by(json!({"user_results":{"result":{"legacy":{"screen_name":"ALICE"}}}}));
            assert_eq!(judge(true, Some(&same), None, USER), posted("55"));
        }

        #[test]
        fn an_author_that_cannot_be_read() {
            assert_eq!(judge(true, Some(&by(json!({}))), None, USER), posted("55"));
        }
    }

    mod into_result {
        use super::*;

        #[test]
        fn a_post_confirmed_by_the_response() {
            let verdict = Verdict::Posted {
                tweet_id: "123".into(),
                confirmed_by: ConfirmedBy::Response,
            };
            assert_eq!(
                into_result(verdict, 5, 0).unwrap(),
                json!({
                    "tweetId": "123",
                    "url": "https://x.com/i/status/123",
                    "weightedLength": 5,
                    "confirmedBy": "response",
                })
            );
        }

        #[test]
        fn a_post_confirmed_by_the_toast() {
            let verdict = Verdict::Posted {
                tweet_id: "77".into(),
                confirmed_by: ConfirmedBy::Toast,
            };
            assert_eq!(into_result(verdict, 5, 0).unwrap()["confirmedBy"], "toast");
        }

        #[test]
        fn a_post_by_another_author_is_account_mismatch_with_the_id() {
            let verdict = Verdict::WrongAuthor {
                tweet_id: "55".into(),
            };
            let error = into_result(verdict, 1, 2).unwrap_err();
            assert_eq!(
                (
                    error.code.as_str(),
                    &error.details["postAttempted"],
                    &error.details["tweetId"],
                    &error.details["url"],
                    &error.details["uploadAttempts"],
                    error.details["nextStep"].is_string(),
                ),
                (
                    "ACCOUNT_MISMATCH",
                    &json!(true),
                    &json!("55"),
                    &json!("https://x.com/i/status/55"),
                    &json!(2),
                    true,
                )
            );
        }

        #[test]
        fn a_2xx_rejection_is_api_rejected_with_numeric_codes_only() {
            let rejected = obs(
                Some(200),
                Some(json!({"errors":[{"code":226,"message":"secret text"}]})),
                false,
            );
            let error = into_result(judge(true, Some(&rejected), None, USER), 5, 0).unwrap_err();
            assert_eq!(
                (
                    error.code.as_str(),
                    &error.details["rejectionReasons"],
                    &error.details["xErrorCode"],
                    &error.details["xHttpStatus"],
                    &error.details["xRejected"],
                    &error.details["postAttempted"],
                    &error.details["stage"],
                    error.details["nextStep"].is_string(),
                ),
                (
                    "API_REJECTED",
                    &json!(["automation_suspected"]),
                    &json!(226),
                    &json!(200),
                    &json!(true),
                    &json!(true),
                    &json!("post_creation"),
                    true,
                )
            );
        }

        #[test]
        fn a_rejection_never_carries_the_text_of_x() {
            let rejected = obs(
                Some(200),
                Some(json!({"errors":[{"code":226,"message":"secret text"}]})),
                false,
            );
            let error = into_result(judge(true, Some(&rejected), None, USER), 5, 0).unwrap_err();
            assert!(!error.value().to_string().contains("secret text"));
        }

        #[test]
        fn a_4xx_rejection_is_api_http_error() {
            let limited = obs(Some(429), None, false);
            let error = into_result(judge(true, Some(&limited), None, USER), 5, 0).unwrap_err();
            assert_eq!(
                (
                    error.code.as_str(),
                    &error.details["rejectionReasons"],
                    &error.details["xRejected"],
                ),
                ("API_HTTP_ERROR", &json!(["rate_limit"]), &json!(true))
            );
        }

        #[test]
        fn an_uncertain_verdict_is_post_uncertain_with_the_upload_count() {
            let error = into_result(Verdict::Uncertain(Uncertain::NoPostId), 1, 3).unwrap_err();
            assert_eq!(
                (
                    error.code.as_str(),
                    &error.details["postAttempted"],
                    &error.details["uploadAttempts"],
                    &error.details["stage"],
                ),
                (
                    "POST_UNCERTAIN",
                    &json!(true),
                    &json!(3),
                    &json!("post_creation"),
                )
            );
        }
    }
}
