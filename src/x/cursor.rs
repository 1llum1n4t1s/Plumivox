//! 続き取得の cursor（v3）。
//!
//! 形は `{v:3, tool, account, userName, conditions, boundary:{oldestId, time, order?}}` を base64url にしたもので、
//! 署名はない（改変検知ではなく、別ツール・別アカウント・別条件への流用と形式違いの拒否が目的）。
//! 復号では全欄を厳密に検証し、旧 v2（`plumivox-feed.`・`plumivox-search.`）は形式違いとして拒否する。

use base64::{Engine, engine::general_purpose::URL_SAFE_NO_PAD};
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};

use crate::error::{AppError, Result};
use crate::x::timeline::{compare_ids, is_post_id};

const PREFIX: &str = "plumivox-cursor.v3.";
/// cursor 全体の長さの上限
const MAX_LEN: usize = 2048;
const VERSION: u64 = 3;

/// 読み取りの境界（最後に返した投稿）
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Boundary {
    /// 最後に返した投稿の ID
    #[serde(rename = "oldestId")]
    pub oldest_id: String,
    /// その投稿の時刻（エポック秒）
    pub time: i64,
    /// その投稿がいた項目（会話の組）の並び順の ID。応答から読めたときだけ付く（無い cursor も受け付ける）
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub order: Option<String>,
}

impl Boundary {
    /// ID は数字、時刻は 0 以上、並び順は投稿の ID 以上（組の中の最大の ID なので）
    fn is_valid(&self) -> bool {
        is_post_id(&self.oldest_id)
            && self.time >= 0
            && self
                .order
                .as_deref()
                .is_none_or(|o| is_post_id(o) && compare_ids(o, &self.oldest_id).is_ge())
    }
}

/// cursor を結び付ける対象（復号で全て一致を確かめる）
#[derive(Debug, Clone, Copy)]
pub struct Binding<'a> {
    /// `search_tweets`・`get_my_posts`・`get_following_feed`
    pub tool: &'a str,
    /// アカウントの設定名
    pub account: &'a str,
    /// X のユーザー名（大文字小文字は区別しない）
    pub user_name: &'a str,
    /// [`condition_hash`] の値
    pub conditions: &'a str,
}

#[derive(Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct Wire {
    v: u64,
    tool: String,
    account: String,
    #[serde(rename = "userName")]
    user_name: String,
    conditions: String,
    boundary: Boundary,
}

/// 条件（検索語・期間・範囲など）のハッシュ。各部分は長さ付きで連結し、区切りの曖昧さをなくす
pub fn condition_hash(tool: &str, parts: &[&str]) -> String {
    let mut hasher = Sha256::new();
    for part in std::iter::once(&tool).chain(parts) {
        hasher.update(part.len().to_le_bytes());
        hasher.update(part.as_bytes());
    }
    hex::encode(hasher.finalize())
}

fn invalid() -> AppError {
    AppError::new(
        "INVALID_CURSOR",
        "The cursor is invalid, was issued for another tool, account or condition, or is an old format.",
    )
}

/// cursor を作る。境界の形が正しくないときは `None`
pub fn encode(binding: &Binding, boundary: &Boundary) -> Option<String> {
    if !boundary.is_valid() {
        return None;
    }
    let wire = Wire {
        v: VERSION,
        tool: binding.tool.to_string(),
        account: binding.account.to_string(),
        user_name: binding.user_name.to_ascii_lowercase(),
        conditions: binding.conditions.to_string(),
        boundary: boundary.clone(),
    };
    let cursor = format!(
        "{PREFIX}{}",
        URL_SAFE_NO_PAD.encode(serde_json::to_vec(&wire).ok()?)
    );
    (cursor.len() <= MAX_LEN).then_some(cursor)
}

/// cursor を検証して境界を返す。形式・版・ツール・アカウント・ユーザー名・条件のどれかが違えば `INVALID_CURSOR`
pub fn decode(cursor: &str, binding: &Binding) -> Result<Boundary> {
    let payload = cursor
        .strip_prefix(PREFIX)
        .filter(|_| cursor.len() <= MAX_LEN)
        .ok_or_else(invalid)?;
    let bytes = URL_SAFE_NO_PAD.decode(payload).map_err(|_| invalid())?;
    if URL_SAFE_NO_PAD.encode(&bytes) != payload {
        return Err(invalid());
    }
    let wire: Wire = serde_json::from_slice(&bytes).map_err(|_| invalid())?;
    let matches = wire.v == VERSION
        && wire.tool == binding.tool
        && wire.account == binding.account
        && wire.user_name == binding.user_name.to_ascii_lowercase()
        && wire.conditions == binding.conditions
        && wire.boundary.is_valid();
    if matches {
        Ok(wire.boundary)
    } else {
        Err(invalid())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn binding<'a>(conditions: &'a str) -> Binding<'a> {
        Binding {
            tool: "get_my_posts",
            account: "main",
            user_name: "Alice_Example",
            conditions,
        }
    }

    fn boundary() -> Boundary {
        Boundary {
            oldest_id: "1002".into(),
            time: 1_539_202_764,
            order: Some("1005".into()),
        }
    }

    #[test]
    fn round_trips_and_ignores_user_name_case() {
        let c = encode(&binding("h"), &boundary()).unwrap();
        let mut other = binding("h");
        other.user_name = "alice_example";
        assert_eq!(decode(&c, &other).unwrap(), boundary());
    }

    #[test]
    fn rejects_every_mismatch() {
        let c = encode(&binding("h"), &boundary()).unwrap();
        let mut tool = binding("h");
        tool.tool = "search_tweets";
        let mut account = binding("h");
        account.account = "sub";
        let mut user = binding("h");
        user.user_name = "someone_else";
        for b in [binding("other"), tool, account, user] {
            assert_eq!(decode(&c, &b).unwrap_err().code, "INVALID_CURSOR");
        }
    }

    #[test]
    fn rejects_old_formats_noise_and_tampered_fields() {
        let b = binding("h");
        for bad in [
            "",
            "plumivox-feed.abc.def",
            "plumivox-search.abc",
            "plumivox-cursor.v3.",
            "plumivox-cursor.v3.!!!",
        ] {
            assert_eq!(decode(bad, &b).unwrap_err().code, "INVALID_CURSOR", "{bad}");
        }
        let forge = |json: &str| format!("{PREFIX}{}", URL_SAFE_NO_PAD.encode(json));
        let ok = r#"{"v":3,"tool":"get_my_posts","account":"main","userName":"alice_example","conditions":"h","boundary":{"oldestId":"1","time":1}}"#;
        assert!(decode(&forge(ok), &b).is_ok());
        for bad in [
            ok.replace(r#""v":3"#, r#""v":2"#),
            ok.replace(r#""oldestId":"1""#, r#""oldestId":"x1""#),
            ok.replace(r#""time":1"#, r#""time":-1"#),
            ok.replace(r#""time":1}"#, r#""time":1,"extra":1}"#),
            ok.replace(r#""time":1}"#, r#""time":1,"order":"x1"}"#),
            ok.replace(r#""time":1}"#, r#""time":1,"order":"0"}"#),
            ok.replace(r#""conditions":"h","#, ""),
        ] {
            assert_eq!(
                decode(&forge(&bad), &b).unwrap_err().code,
                "INVALID_CURSOR",
                "{bad}"
            );
        }
        assert!(
            encode(
                &b,
                &Boundary {
                    oldest_id: "x".into(),
                    time: 1,
                    order: None,
                }
            )
            .is_none()
        );
    }

    #[test]
    fn condition_hash_separates_parts() {
        assert_ne!(
            condition_hash("t", &["ab", "c"]),
            condition_hash("t", &["a", "bc"])
        );
        assert_eq!(condition_hash("t", &["a"]), condition_hash("t", &["a"]));
    }
}
