//! 続き取得の cursor（v3）。
//!
//! 形は `{v:3, tool, account, userName, conditions, boundary:{oldestId, time, order?, top?, earlier?, reposts?, pins?, pinned?}}` を base64url にしたもので、
//! 署名はない（改変検知ではなく、別ツール・別アカウント・別条件への流用と形式違いの拒否が目的）。
//! 復号では全欄を厳密に検証し、旧 v2（`plumivox-feed.`・`plumivox-search.`）は形式違いとして拒否する。

use base64::{Engine, engine::general_purpose::URL_SAFE_NO_PAD};
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};

use crate::error::{AppError, Result};
use crate::x::timeline::{compare_ids, is_post_id};

const PREFIX: &str = "plumivox-cursor.v3.";
/// cursor 全体の長さの上限
const MAX_LEN: usize = 4096;
const VERSION: u64 = 3;
/// 返した投稿の ID の数の上限
pub const MAX_EARLIER: usize = 60;
/// 位置より後に返した、並び順の不確かな投稿の数の上限
pub const MAX_REPOSTS: usize = 40;
/// 返した固定投稿の ID の数の上限
pub const MAX_PINS: usize = 5;

/// 続きの位置と、返した投稿。任意の欄は、無い cursor も受け付ける
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Boundary {
    /// 位置の投稿の ID
    #[serde(rename = "oldestId")]
    pub oldest_id: String,
    /// その投稿の時刻（エポック秒）
    pub time: i64,
    /// 位置の項目（会話の組）の並び順の ID
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub order: Option<String>,
    /// 位置が初めて付いたときの最大の並び順。これより新しい ID は、組の元の並び順に数えない
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub top: Option<String>,
    /// 返した投稿のうち `order` 以下の ID（大きい順）
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub earlier: Vec<String>,
    /// 位置より後に返した、並び順の不確かな投稿の ID
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub reposts: Vec<String>,
    /// 返した固定投稿の ID
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub pins: Vec<String>,
    /// 固定投稿だけを返して、位置がまだ先頭か
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub pinned: Option<bool>,
}

impl Boundary {
    /// ID は数字、時刻は 0 以上、並び順は投稿の ID 以上（組の中の最大の ID なので）、返した投稿は上限の数まで
    fn is_valid(&self) -> bool {
        is_post_id(&self.oldest_id)
            && self.time >= 0
            && self.earlier.len() <= MAX_EARLIER
            && self.reposts.len() <= MAX_REPOSTS
            && self.pins.len() <= MAX_PINS
            && self
                .earlier
                .iter()
                .chain(&self.reposts)
                .chain(&self.pins)
                .chain(&self.top)
                .all(|id| is_post_id(id))
            && self
                .order
                .iter()
                .all(|o| is_post_id(o) && compare_ids(o, &self.oldest_id).is_ge())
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

/// cursor を作る。境界の形が正しくないときは `None`。長さの上限を超える間は、`earlier` を小さい ID から減らす
pub fn encode(binding: &Binding, boundary: &Boundary) -> Option<String> {
    if !boundary.is_valid() {
        return None;
    }
    let mut wire = Wire {
        v: VERSION,
        tool: binding.tool.to_string(),
        account: binding.account.to_string(),
        user_name: binding.user_name.to_ascii_lowercase(),
        conditions: binding.conditions.to_string(),
        boundary: boundary.clone(),
    };
    loop {
        let cursor = format!(
            "{PREFIX}{}",
            URL_SAFE_NO_PAD.encode(serde_json::to_vec(&wire).ok()?)
        );
        if cursor.len() <= MAX_LEN {
            return Some(cursor);
        }
        wire.boundary.earlier.pop()?;
    }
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
            earlier: vec!["1010".into()],
            pinned: Some(false),
            top: Some("1011".into()),
            reposts: vec!["7".into()],
            pins: vec!["9".into()],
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
    fn the_largest_boundary_fits_in_the_cursor() {
        let id = "9".repeat(30);
        let mut largest = boundary();
        largest.oldest_id.clone_from(&id);
        largest.order = Some(id.clone());
        largest.earlier = vec![id; MAX_EARLIER];
        let hash = condition_hash("t", &[]);
        let c = encode(&binding(&hash), &largest).unwrap();
        assert_eq!(decode(&c, &binding(&hash)).unwrap(), largest);
    }

    #[test]
    fn a_too_long_boundary_is_cut_from_the_end_of_the_returned_posts() {
        let id = "9".repeat(30);
        let mut largest = boundary();
        largest.oldest_id.clone_from(&id);
        largest.order = Some(id.clone());
        largest.top = Some(id.clone());
        largest.earlier = vec![id.clone(); MAX_EARLIER];
        largest.reposts = vec![id.clone(); MAX_REPOSTS];
        largest.pins = vec![id; MAX_PINS];
        let c = encode(&binding("h"), &largest).unwrap();
        let got = decode(&c, &binding("h")).unwrap();
        assert!(c.len() <= MAX_LEN && got.earlier.len() < MAX_EARLIER);
        largest.earlier = got.earlier.clone();
        assert_eq!(got, largest);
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
            ok.replace(r#""time":1}"#, r#""time":1,"earlier":["x1"]}"#),
            ok.replace(
                r#""time":1}"#,
                &format!(r#""time":1,"earlier":[{}]}}"#, ["\"1\""; 61].join(",")),
            ),
            ok.replace(
                r#""time":1}"#,
                &format!(r#""time":1,"reposts":[{}]}}"#, ["\"1\""; 41].join(",")),
            ),
            ok.replace(
                r#""time":1}"#,
                &format!(r#""time":1,"pins":[{}]}}"#, ["\"1\""; 6].join(",")),
            ),
            ok.replace(r#""time":1}"#, r#""time":1,"top":"x1"}"#),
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
                    earlier: Vec::new(),
                    pinned: None,
                    ..Boundary::default()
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
