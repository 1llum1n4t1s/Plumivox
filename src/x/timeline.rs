//! タイムライン応答（GraphQL の JSON）からの投稿の抜き出し（純粋関数。通信もブラウザも使わない）。
//!
//! 操作名ごとの JSON の形には依らず、`__typename:"Tweet"` を持つオブジェクトを構造走査で拾う。
//! 広告（`promotedMetadata`・`entryId` が `promoted` で始まる項目）は数えて除き、
//! ボトムの cursor（`cursorType:"Bottom"`）も取り出す。返す本文は信頼できない外部データ。

use std::cmp::Ordering;

use serde_json::{Value, json};

/// 検索（`search_tweets`）
pub const SEARCH_OPERATIONS: &[&str] = &["SearchTimeline", "SearchByRawQuery"];
/// プロフィール（`get_my_posts`）
pub const PROFILE_OPERATIONS: &[&str] = &[
    "UserTweets",
    "UserOriginalsTimeline",
    "UserTweetsAndReplies",
];
/// 投稿の詳細（`get_tweets`）
pub const DETAIL_OPERATIONS: &[&str] = &["TweetDetail", "TweetResultByRestId"];
/// ホームの「フォロー中」（`get_following_feed`）
pub const FOLLOWING_OPERATIONS: &[&str] = &["HomeLatestTimeline", "HomeLatestTimelineQuery"];

/// 走査の深さの上限（壊れた・悪意のある入れ子で溢れないように）
const MAX_DEPTH: usize = 96;
/// 投稿 ID の最大桁数（既存の検証と同じ）
const MAX_ID_DIGITS: usize = 30;

/// 投稿者
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Author {
    pub id: Option<String>,
    pub user_name: Option<String>,
    pub name: Option<String>,
}

/// 投稿 1 件（出力の欄は従来の `normalize` と同じ）。取れなかった欄は `None`・`false`・空のまま
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Post {
    pub id: String,
    pub text: String,
    pub created_at: Option<String>,
    pub author: Option<Author>,
    pub is_reply: bool,
    pub is_retweet: bool,
    pub is_quote: bool,
    /// 続きの読み飛ばしだけに使う（出力しない）
    pub order: Order,
    /// 先頭に固定された投稿（応答の項目の種類か、画面の見出しから分かるときだけ。出力しない）
    pub pinned: bool,
    /// リポストの元の投稿の ID（応答から分かるときだけ。続きの読み飛ばしに使う。出力しない）
    pub original: Option<String>,
}

/// 一覧の中の並び順の手がかり
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub enum Order {
    /// 自分の ID の順
    #[default]
    Own,
    /// 同じ項目（会話の組）の中の最大の ID の順。項目の中では古い親が新しい返信より先に並ぶ
    Group(String),
    /// 順を決められない（DOM 方式のリポストなど）
    Unknown,
}

impl Post {
    /// 出力の JSON（`id`・`url`・`text`・`createdAt`・`author`・`isReply`・`isRetweet`・`isQuote`）
    pub fn to_json(&self) -> Value {
        let author = self
            .author
            .as_ref()
            .map(|a| json!({"id": a.id, "userName": a.user_name, "name": a.name}));
        json!({
            "id": self.id,
            "url": format!("https://x.com/i/status/{}", self.id),
            "text": self.text,
            "createdAt": self.created_at,
            "author": author,
            "isReply": self.is_reply,
            "isRetweet": self.is_retweet,
            "isQuote": self.is_quote,
        })
    }
}

/// 応答の本文の形（X の本文・メッセージは見ず、形だけを分ける）
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub enum Shape {
    /// タイムラインの `instructions` か投稿が見つかった（0 件でも正しい形）
    Timeline,
    /// `errors` だけで、タイムラインが無い
    ErrorsOnly,
    /// どちらでもない（形が認識できない）
    #[default]
    Unrecognized,
}

/// 1 つの応答から抜き出した結果
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Extracted {
    /// 本文の形
    pub shape: Shape,
    /// `instructions`（配列）が見つかった
    has_instructions: bool,
    /// 紙面の順（広告を除く。重複の除去は呼び出し側）
    pub posts: Vec<Post>,
    /// 除いた広告の項目数
    pub skipped_promoted: usize,
    /// 除いた広告の投稿 ID（画面の投稿と応答を照合するときに読み飛ばす）
    pub promoted_ids: Vec<String>,
    /// `cursorType:"Bottom"` の値（無ければ `None`）
    pub bottom_cursor: Option<String>,
}

/// 応答の JSON から投稿・広告数・ボトムの cursor を抜き出す
pub fn extract(root: &Value) -> Extracted {
    let mut out = Extracted::default();
    walk(root, &mut out, 0, false);
    let has_errors = root["errors"].as_array().is_some_and(|e| !e.is_empty());
    out.shape = if out.has_instructions || !out.posts.is_empty() || out.skipped_promoted > 0 {
        Shape::Timeline
    } else if has_errors {
        Shape::ErrorsOnly
    } else {
        Shape::Unrecognized
    };
    out
}

/// 投稿 ID（数字だけの文字列）どうしの大小。桁数、同じ桁数なら辞書順
pub fn compare_ids(a: &str, b: &str) -> Ordering {
    a.len().cmp(&b.len()).then_with(|| a.cmp(b))
}

/// 投稿 ID として使える文字列か（数字だけ・1〜30桁）
pub fn is_post_id(s: &str) -> bool {
    !s.is_empty() && s.len() <= MAX_ID_DIGITS && s.bytes().all(|b| b.is_ascii_digit())
}

/// X の日時（`Wed Oct 10 20:19:24 +0000 2018`）をエポック秒にする
pub fn parse_created_at(s: &str) -> Option<i64> {
    chrono::DateTime::parse_from_str(s, "%a %b %d %H:%M:%S %z %Y")
        .ok()
        .map(|t| t.timestamp())
}

/// 項目（組）の中の投稿へ、組の最大の ID を並び順として付ける
fn set_group_order(posts: &mut [Post]) {
    let Some(key) = posts
        .iter()
        .map(|p| &p.id)
        .max_by(|a, b| compare_ids(a, b))
        .cloned()
    else {
        return;
    };
    for post in posts {
        post.order = Order::Group(key.clone());
    }
}

/// `in_entry` は、一番外側の `entryId` を持つ項目の中にいるか
fn walk(v: &Value, out: &mut Extracted, depth: usize, in_entry: bool) {
    if depth > MAX_DEPTH {
        return;
    }
    match v {
        Value::Array(items) => items.iter().for_each(|i| walk(i, out, depth + 1, in_entry)),
        Value::Object(map) => {
            if is_promoted(v) {
                if tweet_ids(v, &mut out.promoted_ids, 0) {
                    out.skipped_promoted += 1;
                }
                return;
            }
            if let Some(post) = tweet_from(v) {
                out.posts.push(post);
                return;
            }
            if map.get("instructions").is_some_and(Value::is_array) {
                out.has_instructions = true;
            }
            if out.bottom_cursor.is_none() {
                out.bottom_cursor = bottom_cursor(v);
            }
            let entry = !in_entry
                && ["entryId", "entry_id"]
                    .iter()
                    .any(|key| map.get(*key).is_some_and(Value::is_string));
            let start = out.posts.len();
            map.values()
                .for_each(|c| walk(c, out, depth + 1, in_entry || entry));
            if entry {
                set_group_order(&mut out.posts[start..]);
            }
            if ["type", "__typename"]
                .iter()
                .any(|key| map.get(*key).is_some_and(|kind| kind == "TimelinePinEntry"))
            {
                out.posts[start..].iter_mut().for_each(|p| p.pinned = true);
            }
        }
        _ => {}
    }
}

fn is_promoted(v: &Value) -> bool {
    ["promotedMetadata", "promoted_metadata"]
        .iter()
        .any(|key| v.get(key).is_some_and(|m| !m.is_null()))
        || ["entryId", "entry_id"].iter().any(|key| {
            v.get(key)
                .and_then(Value::as_str)
                .is_some_and(|id| id.starts_with("promoted"))
        })
}

/// 投稿を含むかを返し、含む投稿の ID を `ids` へ足す
fn tweet_ids(v: &Value, ids: &mut Vec<String>, depth: usize) -> bool {
    if depth > MAX_DEPTH {
        return false;
    }
    let children: Vec<&Value> = match v {
        Value::Array(items) => items.iter().collect(),
        Value::Object(map) => map.values().collect(),
        _ => return false,
    };
    let tweet = v["__typename"] == "Tweet";
    if tweet {
        ids.extend(v["rest_id"].as_str().map(str::to_string));
    }
    children
        .into_iter()
        .fold(tweet, |found, c| tweet_ids(c, ids, depth + 1) || found)
}

fn bottom_cursor(v: &Value) -> Option<String> {
    if v["cursorType"] != "Bottom" && v["cursor_type"] != "Bottom" {
        return None;
    }
    v["value"]
        .as_str()
        .filter(|s| !s.is_empty())
        .map(str::to_string)
}

/// `TweetWithVisibilityResults` の包みを外して、`Tweet` を返す
fn inner_tweet(result: &Value) -> Option<&Value> {
    let tweet = if result["__typename"] == "TweetWithVisibilityResults" {
        result.get("tweet")?
    } else {
        result
    };
    (tweet["__typename"] == "Tweet").then_some(tweet)
}

fn tweet_from(v: &Value) -> Option<Post> {
    if v["__typename"] != "Tweet" {
        return None;
    }
    let id = v["rest_id"].as_str().filter(|s| is_post_id(s))?;
    let legacy = v.get("legacy").filter(|l| l.is_object())?;
    let author = author_of(v);
    let retweeted = ["retweeted_status_result", "retweeted_status_results"]
        .iter()
        .filter_map(|key| legacy.get(key)?.get("result"))
        .find_map(inner_tweet);
    let text = match retweeted {
        Some(inner) => retweet_text(inner, v),
        None => text_of(v),
    };
    // 新しい画面の応答（`details` を持つ）は、会話の先頭の ID が自分と違えば返信（リポストは元の投稿の会話の ID を持ちうるので除く）
    let in_other_conversation = retweeted.is_none()
        && v["details"].is_object()
        && legacy["conversation_id_str"]
            .as_str()
            .is_some_and(|c| is_post_id(c) && c != id);
    Some(Post {
        id: id.to_string(),
        text,
        created_at: legacy["created_at"]
            .as_str()
            .map(str::to_string)
            .or_else(|| created_at_from_ms(&v["details"]["created_at_ms"])),
        author,
        is_reply: in_other_conversation
            || legacy["in_reply_to_status_id_str"]
                .as_str()
                .is_some_and(|s| !s.is_empty()),
        is_retweet: retweeted.is_some(),
        is_quote: legacy["is_quote_status"] == true
            || v["quoted_status_result"].is_object()
            || v["quoted_tweet_results"].is_object(),
        order: Order::Own,
        pinned: false,
        original: retweeted
            .and_then(|inner| inner["rest_id"].as_str())
            .filter(|s| is_post_id(s))
            .map(str::to_string),
    })
}

/// 新しい画面の応答の `created_at_ms`（ミリ秒）を、従来の応答と同じ日時の書き方にする
fn created_at_from_ms(ms: &Value) -> Option<String> {
    let time = chrono::DateTime::from_timestamp_millis(ms.as_i64()?)?;
    Some(time.format("%a %b %d %H:%M:%S %z %Y").to_string())
}

/// リポストは、省略された `RT @user: …` ではなく元の投稿の全文を使う
fn retweet_text(inner: &Value, outer: &Value) -> String {
    match author_of(inner).and_then(|a| a.user_name) {
        Some(user) => format!("RT @{user}: {}", text_of(inner)),
        None => text_of(outer),
    }
}

/// 長文（note_tweet）があればその全文、無ければ `legacy.full_text`、新しい画面の応答なら `details.full_text`
fn text_of(tweet: &Value) -> String {
    tweet["note_tweet"]["note_tweet_results"]["result"]["text"]
        .as_str()
        .or_else(|| tweet["legacy"]["full_text"].as_str())
        .or_else(|| tweet["details"]["full_text"].as_str())
        .unwrap_or("")
        .to_string()
}

fn author_of(tweet: &Value) -> Option<Author> {
    let user = tweet.get("core")?.get("user_results")?.get("result")?;
    if !user.is_object() {
        return None;
    }
    let pick = |key: &str| {
        user["core"][key]
            .as_str()
            .or_else(|| user["legacy"][key].as_str())
            .map(str::to_string)
    };
    let author = Author {
        id: user["rest_id"].as_str().map(str::to_string),
        user_name: pick("screen_name"),
        name: pick("name"),
    };
    (author != Author::default()).then_some(author)
}

#[cfg(test)]
mod tests {
    use super::*;

    const SEARCH: &str = include_str!("testdata/search_timeline.json");

    fn extracted() -> Extracted {
        extract(&serde_json::from_str::<Value>(SEARCH).unwrap())
    }

    #[test]
    fn extracts_posts_in_page_order_without_ads_or_nested_tweets() {
        let e = extracted();
        let ids: Vec<&str> = e.posts.iter().map(|p| p.id.as_str()).collect();
        assert_eq!(ids, ["1002", "1001", "1000", "999"]);
        assert_eq!(e.skipped_promoted, 1);
        assert_eq!(e.bottom_cursor.as_deref(), Some("bottom-token"));
    }

    #[test]
    fn long_post_uses_note_tweet_and_new_user_layout() {
        let p = &extracted().posts[0];
        assert_eq!(p.text, "full long text from note tweet");
        let a = p.author.as_ref().unwrap();
        assert_eq!(a.user_name.as_deref(), Some("alice_example"));
        assert_eq!(a.name.as_deref(), Some("Alice Example"));
        assert_eq!(a.id.as_deref(), Some("501"));
        assert_eq!(
            p.created_at.as_deref(),
            Some("Wed Oct 10 20:19:24 +0000 2018")
        );
    }

    #[test]
    fn visibility_wrapper_reply_and_quote_flags() {
        let p = &extracted().posts[1];
        assert_eq!(p.id, "1001");
        assert!(p.is_reply && p.is_quote && !p.is_retweet);
        assert_eq!(
            p.author.as_ref().unwrap().user_name.as_deref(),
            Some("bob_example")
        );
    }

    #[test]
    fn retweet_takes_the_original_full_text() {
        let p = &extracted().posts[2];
        assert!(p.is_retweet);
        assert_eq!(p.text, "RT @carol_example: original full text");
    }

    #[test]
    fn output_json_keeps_the_existing_fields() {
        let v = extracted().posts[3].to_json();
        assert_eq!(v["url"], "https://x.com/i/status/999");
        assert_eq!(v["author"], Value::Null);
        assert_eq!(v["createdAt"], Value::Null);
        assert_eq!(v["isReply"], false);
    }

    mod compare_ids {
        use super::*;

        #[test]
        fn a_shorter_id_is_older_even_if_it_sorts_later_as_text() {
            assert_eq!(compare_ids("99", "100"), Ordering::Less);
        }

        #[test]
        fn equal_length_ids_compare_as_text() {
            assert_eq!(compare_ids("101", "100"), Ordering::Greater);
        }

        #[test]
        fn the_same_id() {
            assert_eq!(compare_ids("100", "100"), Ordering::Equal);
        }
    }

    mod is_post_id {
        use super::*;

        #[test]
        fn digits_only() {
            assert!(is_post_id("1539202764000000000"));
        }

        #[test]
        fn a_letter_inside() {
            assert!(!is_post_id("12a"));
        }

        #[test]
        fn an_empty_string() {
            assert!(!is_post_id(""));
        }

        #[test]
        fn exactly_30_digits() {
            assert!(is_post_id(&"1".repeat(30)));
        }

        #[test]
        fn more_than_30_digits() {
            assert!(!is_post_id(&"1".repeat(31)));
        }
    }

    mod extract {
        use super::*;

        fn tweet(id: &str) -> Value {
            json!({"__typename": "Tweet", "rest_id": id, "legacy": {"full_text": "t"}})
        }

        fn ids(root: &Value) -> Vec<String> {
            extract(root).posts.into_iter().map(|p| p.id).collect()
        }

        #[test]
        fn a_post_with_a_non_numeric_id_is_ignored() {
            assert!(ids(&json!([tweet("x7")])).is_empty());
        }

        #[test]
        fn a_tweet_without_a_legacy_object_is_ignored() {
            let root = json!([{"__typename": "Tweet", "rest_id": "7"}]);
            assert!(ids(&root).is_empty());
        }

        #[test]
        fn a_promoted_metadata_item_is_counted_and_not_read() {
            let root = json!([{"promotedMetadata": {"x": 1}, "content": tweet("8")}]);
            let e = extract(&root);
            assert_eq!((e.posts.len(), e.skipped_promoted), (0, 1));
        }

        #[test]
        fn a_null_promoted_metadata_is_not_an_ad() {
            let root = json!([{"promotedMetadata": null, "content": tweet("8")}]);
            assert_eq!(ids(&root), ["8"]);
        }

        #[test]
        fn a_promoted_entry_id_is_counted_and_not_read() {
            let root = json!([{"entryId": "promoted-tweet-1", "content": tweet("8")}]);
            let e = extract(&root);
            assert_eq!((e.posts.len(), e.skipped_promoted), (0, 1));
        }

        #[test]
        fn a_promoted_item_without_a_tweet_is_not_counted() {
            let root = json!([{"entryId": "promoted-1", "content": {"x": 1}}]);
            assert_eq!(extract(&root).skipped_promoted, 0);
        }

        #[test]
        fn a_promoted_item_with_a_tweet_nested_deeply_is_counted() {
            let root = json!([{"entryId": "promoted-1", "a": {"b": [{"c": tweet("8")}]}}]);
            assert_eq!(extract(&root).skipped_promoted, 1);
        }

        #[test]
        fn a_quoted_tweet_inside_a_post_is_not_a_separate_post() {
            let mut outer = tweet("10");
            outer["quoted_status_result"] = json!({"result": tweet("9")});
            assert_eq!(ids(&json!([outer])), ["10"]);
        }

        /// `data-testid` の無い画面の応答の形（2026-12-23 に UserOriginalsTimeline で確かめた欄だけ）
        fn relay_tweet(id: &str, conversation: &str) -> Value {
            json!({
                "__typename": "Tweet",
                "rest_id": id,
                "core": {"user_results": {"result": {"rest_id": "501",
                    "core": {"name": "Alice", "screen_name": "alice"}}}},
                "details": {"created_at_ms": 1_539_202_764_000_i64, "full_text": "relay text"},
                "legacy": {"conversation_id_str": conversation},
            })
        }

        #[test]
        fn a_post_in_the_relay_layout() {
            let mut quoting = relay_tweet("10", "10");
            quoting["quoted_tweet_results"] = json!({"result": relay_tweet("9", "9")});
            let expected = Post {
                id: "10".into(),
                text: "relay text".into(),
                created_at: Some("Wed Oct 10 20:19:24 +0000 2018".into()),
                author: Some(Author {
                    id: Some("501".into()),
                    user_name: Some("alice".into()),
                    name: Some("Alice".into()),
                }),
                is_reply: false,
                is_retweet: false,
                is_quote: true,
                order: Order::Own,
                pinned: false,
                original: None,
            };
            assert_eq!(extract(&json!([quoting])).posts, [expected]);
        }

        #[test]
        fn posts_of_a_conversation_entry_share_the_newest_id_as_the_order() {
            let item = |id: &str| json!({"entryId": format!("item-{id}"), "item": tweet(id)});
            let root = json!([
                {"entryId": "conversation-1", "content": {"items": [item("50"), item("200")]}},
                {"entry_id": "tweet-180", "content": tweet("180")},
            ]);
            let posts = extract(&root).posts;
            let orders: Vec<&Order> = posts.iter().map(|p| &p.order).collect();
            let group = |id: &str| Order::Group(id.into());
            assert_eq!(orders, [&group("200"), &group("200"), &group("180")]);
            assert_eq!(posts[0].to_json().get("order"), None);
        }

        #[test]
        fn only_the_post_of_a_pin_entry_is_pinned() {
            let root = json!({"instructions": [
                {"type": "TimelinePinEntry", "entry": {"entryId": "tweet-5", "content": tweet("5")}},
                {"type": "TimelineAddEntries", "entries": [{"entryId": "tweet-9", "content": tweet("9")}]},
            ]});
            let pinned: Vec<(String, bool)> = extract(&root)
                .posts
                .into_iter()
                .map(|p| (p.id, p.pinned))
                .collect();
            assert_eq!(pinned, [("5".to_string(), true), ("9".to_string(), false)]);
        }

        #[test]
        fn a_relay_repost_takes_the_original_text() {
            let mut repost = relay_tweet("10", "9");
            repost["legacy"]["retweeted_status_results"] = json!({"result": relay_tweet("9", "9")});
            repost["details"]["full_text"] = json!("RT @alice: relay…");
            let post = &extract(&repost).posts[0];
            assert!(post.is_retweet && !post.is_reply);
            assert_eq!(post.text, "RT @alice: relay text");
        }

        #[test]
        fn a_relay_post_in_another_conversation_is_a_reply() {
            assert!(extract(&relay_tweet("10", "7")).posts[0].is_reply);
        }

        #[test]
        fn relay_ads_and_the_bottom_cursor_use_snake_case_names() {
            let root = json!([
                {"entry_id": "promoted-tweet-1", "content": relay_tweet("8", "8")},
                {"promoted_metadata": {"x": 1}, "content": relay_tweet("7", "7")},
                {"cursor_type": "Bottom", "value": "next"},
            ]);
            let e = extract(&root);
            assert_eq!(
                (
                    e.posts.len(),
                    e.skipped_promoted,
                    e.bottom_cursor.as_deref()
                ),
                (0, 2, Some("next"))
            );
        }

        #[test]
        fn the_first_bottom_cursor_wins() {
            let root = json!([
                {"cursorType": "Bottom", "value": "first"},
                {"cursorType": "Bottom", "value": "second"},
            ]);
            assert_eq!(extract(&root).bottom_cursor.as_deref(), Some("first"));
        }

        #[test]
        fn a_top_cursor_is_not_the_bottom_cursor() {
            let root = json!([{"cursorType": "Top", "value": "t"}]);
            assert_eq!(extract(&root).bottom_cursor, None);
        }

        #[test]
        fn an_empty_bottom_cursor_value_is_ignored() {
            let root = json!([{"cursorType": "Bottom", "value": ""}]);
            assert_eq!(extract(&root).bottom_cursor, None);
        }

        fn nested(depth: usize, leaf: Value) -> Value {
            (0..depth).fold(leaf, |inner, _| json!([inner]))
        }

        #[test]
        fn a_post_at_the_deepest_allowed_level() {
            // 根の配列から数えて深さ MAX_DEPTH の要素まで走査する
            assert_eq!(ids(&nested(MAX_DEPTH, tweet("7"))), ["7"]);
        }

        #[test]
        fn a_post_one_level_too_deep() {
            assert!(ids(&nested(MAX_DEPTH + 1, tweet("7"))).is_empty());
        }

        #[test]
        fn instructions_make_an_empty_timeline() {
            let e = extract(&json!({"data": {"timeline": {"instructions": []}}}));
            assert_eq!(e.shape, Shape::Timeline);
        }

        #[test]
        fn a_post_alone_makes_a_timeline() {
            assert_eq!(extract(&tweet("7")).shape, Shape::Timeline);
        }

        #[test]
        fn an_ad_alone_makes_a_timeline() {
            let root = json!([{"entryId": "promoted-1", "content": tweet("8")}]);
            assert_eq!(extract(&root).shape, Shape::Timeline);
        }

        #[test]
        fn errors_without_a_timeline() {
            let e = extract(&json!({"errors": [{"code": 1}]}));
            assert_eq!(e.shape, Shape::ErrorsOnly);
        }

        #[test]
        fn an_empty_errors_array_is_unrecognized() {
            assert_eq!(extract(&json!({"errors": []})).shape, Shape::Unrecognized);
        }

        #[test]
        fn an_unrelated_object_is_unrecognized() {
            assert_eq!(extract(&json!({"data": {}})).shape, Shape::Unrecognized);
        }

        #[test]
        fn a_timeline_wins_over_errors() {
            let root = json!({"errors": [{"code": 1}], "data": {"instructions": []}});
            assert_eq!(extract(&root).shape, Shape::Timeline);
        }
    }
}
