//! X（x.com）の URL の組み立てと、汎用操作で開いてよい場所の正本。
//!
//! 組み立ては投稿（compose 用のホーム）と読み取り（プロフィール・個別ページ・検索）が使う。
//! 許可・禁止（設計 §4）は、最上位フレームが `https://x.com` であることと、開かせないパスの先頭の表。
//! ブラウザ層の `select`（汎用操作の禁止判定）はこの表を使う。
//! 各関数は分岐が少ないため、単体テストは置かない（`select` の `check_location` と投稿の統合テストが通る）。

use url::Url;

/// 操作してよい唯一のホスト
pub const X_HOST: &str = "x.com";

/// 開かせない X 内のパスの先頭（`/i/premium*` のように先頭一致で見る。大文字小文字は区別しない）
const FORBIDDEN_PATH_PREFIXES: &[&str] = &[
    "/i/premium",
    "/i/verified",
    "/i/monetization",
    "/i/flow",
    "/i/chat",
    "/i/lists/create",
    "/i/communities/create",
    "/i/grok",
    "/i/spaces",
    "/i/jobs",
    "/i/tipjar",
    "/i/payments",
    "/i/ads",
    "/i/report",
    "/i/safety",
    "/i/bookmarks",
];

/// 開かせない X 内のパスの根（そのもの、または `<根>/…`。`/account/switch` などアカウントの切り替え・追加。
/// `/accounting` のようなプロフィールのパスは含めない）
const FORBIDDEN_PATH_ROOTS: &[&str] = &[
    "/account",
    "/settings",
    "/jobs",
    "/messages",
    "/compose",
    "/intent",
    "/share",
    "/logout",
    "/login",
    "/signup",
];

/// X のユーザー名として使える形か（英数字と `_`、1〜15 文字）
pub fn valid_user_name(name: &str) -> bool {
    !name.is_empty()
        && name.len() <= 15
        && name.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'_')
}

/// ツイート ID として使える形か（数字だけ、1〜30 文字）
pub fn valid_status_id(id: &str) -> bool {
    !id.is_empty() && id.len() <= 30 && id.bytes().all(|b| b.is_ascii_digit())
}

/// ホーム（投稿の入口。ホームの上部に投稿欄がある）
pub fn home_url() -> String {
    format!("https://{X_HOST}/home")
}

/// プロフィール。`with_replies` は返信つきの一覧。ユーザー名の形が不正なら `None`
pub fn profile_url(user_name: &str, with_replies: bool) -> Option<String> {
    if !valid_user_name(user_name) {
        return None;
    }
    Some(if with_replies {
        format!("https://{X_HOST}/{user_name}/with_replies")
    } else {
        format!("https://{X_HOST}/{user_name}")
    })
}

/// 個別の投稿のページ（ID だけで開ける形）。ID の形が不正なら `None`
pub fn status_url(id: &str) -> Option<String> {
    valid_status_id(id).then(|| format!("https://{X_HOST}/i/status/{id}"))
}

/// 検索語の全体: 語句を引用符で囲み、期間は `since_time:<秒>`・`until_time:<秒>` で足す。
/// 語句の検証（引用符・バックスラッシュ・制御文字の拒否）は呼び出し側で済ませる
pub fn search_query(keyword: &str, since: Option<i64>, until: Option<i64>) -> String {
    let mut query = format!("\"{keyword}\"");
    if let Some(since) = since {
        query.push_str(&format!(" since_time:{since}"));
    }
    if let Some(until) = until {
        query.push_str(&format!(" until_time:{until}"));
    }
    query
}

/// 検索（最新順）。`query` は `since_time:`・`until_time:` を含む検索語の全体。
/// `following` はフォロー中のアカウントだけ（`pf=on`）。空白は `%20` にする
pub fn search_url(query: &str, following: bool) -> String {
    let mut url = Url::parse(&format!("https://{X_HOST}/search")).expect("fixed search URL");
    {
        let mut pairs = url.query_pairs_mut();
        pairs.append_pair("q", query).append_pair("f", "live");
        if following {
            pairs.append_pair("pf", "on");
        }
    }
    // 検索語の `+` は `%2B` として符号化されるので、残る `+` は空白だけ
    url.as_str().replace('+', "%20")
}

/// 操作の対象にしてよいホストか（`x.com` だけ。サブドメインや似た名前は不可）
pub fn is_x_host(host: &str) -> bool {
    host.eq_ignore_ascii_case(X_HOST)
}

/// 操作を許さない X 内のパスか（大文字小文字は区別しない。末尾の `/` や下位のパスも含む）
pub fn is_forbidden_path(path: &str) -> bool {
    let lower = path.to_lowercase();
    FORBIDDEN_PATH_PREFIXES.iter().any(|p| lower.starts_with(p))
        || FORBIDDEN_PATH_ROOTS.iter().any(|root| {
            lower
                .strip_prefix(root)
                .is_some_and(|rest| rest.is_empty() || rest.starts_with('/'))
        })
}

/// 画面の区分の固定語（診断用。生のパス・ホストは出さない）。
/// `home`・`compose`・`humanCheck`（`/account/access`）・`account`・`flow`・`premium`・`otherForbidden`・`otherAllowed`・`otherHost`
pub fn page_area(host: &str, path: &str) -> &'static str {
    if !is_x_host(host) {
        return "otherHost";
    }
    let lower = path.to_lowercase();
    let under = |root: &str| {
        lower
            .strip_prefix(root)
            .is_some_and(|rest| rest.is_empty() || rest.starts_with('/'))
    };
    if under("/home") {
        "home"
    } else if under("/compose") {
        "compose"
    } else if under("/account/access") {
        // 人間チェック（captcha 等）を求める画面
        "humanCheck"
    } else if under("/account") {
        "account"
    } else if lower.starts_with("/i/flow") {
        "flow"
    } else if lower.starts_with("/i/premium") {
        "premium"
    } else if is_forbidden_path(path) {
        "otherForbidden"
    } else {
        "otherAllowed"
    }
}

/// 汎用操作で開いてよい場所か（ホストが `x.com` で、禁止パスでない）
pub fn is_allowed_destination(host: &str, path: &str) -> bool {
    is_x_host(host) && !is_forbidden_path(path)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn page_area_is_a_fixed_word_without_the_raw_path() {
        for (host, path, area) in [
            ("x.com", "/home", "home"),
            ("x.com", "/Home/", "home"),
            ("x.com", "/compose/post", "compose"),
            ("x.com", "/account/access", "humanCheck"),
            ("x.com", "/account/access/x", "humanCheck"),
            ("x.com", "/account/switch", "account"),
            ("x.com", "/i/flow/login", "flow"),
            ("x.com", "/i/premium_sign_up", "premium"),
            ("x.com", "/settings/account", "otherForbidden"),
            ("x.com", "/alice/status/1", "otherAllowed"),
            ("x.com", "/accounting_firm", "otherAllowed"),
            ("example.com", "/home", "otherHost"),
        ] {
            assert_eq!(page_area(host, path), area, "{host}{path}");
        }
    }

    #[test]
    fn surfaces_that_can_send_are_forbidden_paths() {
        for path in [
            "/i/grok",
            "/i/spaces/start",
            "/i/jobs/123/apply",
            "/jobs",
            "/i/chat",
            "/compose/post",
            "/account",
            "/Account/switch",
            "/account/add",
            "/logout",
        ] {
            assert!(is_forbidden_path(path), "{path}");
        }
        assert!(!is_forbidden_path("/alice/status/123"));
        assert!(!is_forbidden_path("/accounting_firm"));
    }

    /// 単語の根はそのものか `<根>/…` だけ。同じ字で始まるユーザー名のページは開ける
    #[test]
    fn word_roots_do_not_forbid_user_names_that_start_with_them() {
        for root in [
            "settings", "jobs", "messages", "compose", "intent", "share", "logout", "login",
            "signup",
        ] {
            for path in [
                format!("/{root}"),
                format!("/{root}/"),
                format!("/{root}/x"),
                format!("/{}", root.to_uppercase()),
            ] {
                assert!(is_forbidden_path(&path), "{path}");
            }
            let user = format!("/{root}_fan");
            assert!(!is_forbidden_path(&user), "{user}");
        }
        assert_eq!(page_area("x.com", "/composer"), "otherAllowed");
    }

    #[test]
    fn profile_and_status_urls_check_their_inputs() {
        assert_eq!(
            profile_url("alice_1", false).as_deref(),
            Some("https://x.com/alice_1")
        );
        assert_eq!(
            profile_url("alice_1", true).as_deref(),
            Some("https://x.com/alice_1/with_replies")
        );
        for bad in ["", "a/b", "a b", "abcdefghijklmnop", "a?b"] {
            assert!(profile_url(bad, false).is_none(), "{bad}");
        }
        assert_eq!(
            status_url("123").as_deref(),
            Some("https://x.com/i/status/123")
        );
        assert!(status_url("12a").is_none() && status_url("").is_none());
    }
}
