//! タイムラインの DOM 方式の予備経路。ネットワークの応答本文が取れなかったときだけ使う。
//!
//! `page_script.js` の候補（article・投稿者・`/<user>/status/<数字>` へのリンク）から投稿 ID と投稿者を拾い、
//! 本文だけを定数の小さな評価（`article` ごとの `tweetText`。testid の無い画面では `lang` つきの本文の欄）で読む。利用者の入力は JS に埋め込まない。
//! 日時・投稿者 ID・表示名・返信/リポスト/引用の別は取れないので欠けたまま返す（`coverage.source` は `dom`）。
//! 広告も見分けられない。X の画面は表示範囲だけを DOM に残す（仮想化）ため、スクロールのたびに呼ぶ。

use serde_json::Value;

use crate::browser::BrowserError;
use crate::browser::cancel::CancelSignal;
use crate::browser::page::CdpPage;
use crate::browser::script::{self, Candidate, ScriptOptions};
use crate::x::timeline::{Author, Order, Post, compare_ids, is_post_id};

/// 投稿本文の最大文字数（これを超える分は落とす）
const MAX_TEXT_CHARS: usize = 25_000;

/// article ごとの中身を返す定数の式。画面の外のものも含むので、候補（窓の中だけ）とは順番でなく status の ID で
/// 突き合わせる。`links` は入れ子の article を除く status へのリンク、`profile` は最初のプロフィールへのリンク、
/// `social` は「リポストした」などの見出しがあるか。引用など、別の article の中にあるものは `nested`
const READ_TEXTS: &str = r#"(function () {
  // この article 自身の本文（入れ子の article と、引用の枠（article の中の role="link"）の中は除く）
  function ownText(article, selector) {
    var found = article.querySelectorAll(selector);
    for (var k = 0; k < found.length; k++) {
      if (found[k].closest("article") !== article) continue;
      var up = found[k].parentElement;
      while (up !== article && up.getAttribute("role") !== "link") up = up.parentElement;
      if (up === article) return found[k];
    }
    return null;
  }
  var out = [];
  var articles = document.querySelectorAll("article");
  for (var i = 0; i < articles.length; i++) {
    var article = articles[i];
    var links = [];
    var profile = null;
    var anchors = article.querySelectorAll("a[href]");
    for (var j = 0; j < anchors.length && links.length < 20; j++) {
      if (anchors[j].closest("article") !== article) continue;
      var path = anchors[j].getAttribute("href");
      if (/^\/[^\/?#]+\/status\/[0-9]+$/.test(path)) links.push(path);
      else if (profile === null && /^\/[A-Za-z0-9_]+$/.test(path)) profile = path.slice(1);
    }
    var header = article.querySelector('[data-testid="socialContext"]');
    var t = ownText(article, '[data-testid="tweetText"]') || ownText(article, 'div[dir="auto"][lang]');
    out.push({
      nested: !!article.parentElement.closest("article"),
      links: links,
      profile: profile,
      social: !!header && header.closest("article") === article,
      text: t ? String(t.innerText || "").slice(0, 25000) : null
    });
  }
  return out;
})()"#;

/// 画面上の article 1 つ分（ID が見つからなければ `id` は `None`）
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DomArticle {
    /// `@name`
    pub author: Option<String>,
    pub id: Option<String>,
}

/// `/<user>/status/<数字>`（余分な末尾なし）を `(user, id)` に分ける
pub fn status_path(path: &str) -> Option<(&str, &str)> {
    let mut parts = path.strip_prefix('/')?.split('/');
    let (user, kind, id) = (parts.next()?, parts.next()?, parts.next()?);
    let valid = kind == "status" && parts.next().is_none() && is_post_id(id) && !user.is_empty();
    valid.then_some((user, id))
}

/// 候補を文書順に見て、article ごとに「投稿者本人の status リンク」の最初の ID を拾う
pub fn articles(candidates: &[Candidate]) -> Vec<DomArticle> {
    let mut out: Vec<DomArticle> = Vec::new();
    for c in candidates {
        if c.tag == "article" {
            out.push(DomArticle {
                author: c.author.clone(),
                id: None,
            });
        } else if c.in_article
            && let Some(current) = out.last_mut()
            && current.id.is_none()
        {
            current.id = own_status_id(c, current.author.as_deref());
        }
    }
    out
}

fn own_status_id(c: &Candidate, author: Option<&str>) -> Option<String> {
    let (user, id) = status_path(c.href_path.as_deref()?)?;
    let author = author?.trim_start_matches('@');
    (c.href_host.is_none() && user.eq_ignore_ascii_case(author)).then(|| id.to_string())
}

/// article 1 つ分の本文の読み取り
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ArticleText {
    Text(String),
    Missing,
    /// 別の article の中にある（引用元など。一覧の 1 件には数えない）
    Nested,
}

/// 画面の article 1 つ分の中身（`READ_TEXTS` の 1 件）
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ArticleContent {
    pub text: ArticleText,
    links: Vec<String>,
    profile: Option<String>,
    social: bool,
}

impl ArticleContent {
    /// 投稿者 `author` の status リンクのうち、最初のものの ID が `id` か（候補の側の選び方と揃える）
    fn is_post(&self, author: &str, id: &str) -> bool {
        self.links
            .iter()
            .filter_map(|path| status_path(path))
            .find(|(user, _)| user.eq_ignore_ascii_case(author))
            .is_some_and(|(_, found)| found == id)
    }

    /// 見出しがあるか、投稿者より先に別人へのリンクがある（リポストなら ID は元の投稿のもので、一覧の順と合わない）
    fn may_be_repost(&self, author: &str) -> bool {
        self.social
            || self
                .profile
                .as_deref()
                .is_some_and(|p| !p.eq_ignore_ascii_case(author))
    }
}

/// 画面の article ごとの、それ以降（自身を含む）に見える投稿の最大の ID。会話の組は古い順に並ぶので、
/// 組の並び順の代わりにする。引用などの入れ子と、リポストらしいものは数えない
fn newest_from(contents: &[ArticleContent]) -> Vec<Option<&str>> {
    let mut newest: Option<&str> = None;
    let mut out: Vec<Option<&str>> = contents
        .iter()
        .rev()
        .map(|c| {
            let own = c.links.iter().find_map(|path| status_path(path));
            if let Some((user, id)) = own
                && c.text != ArticleText::Nested
                && !c.may_be_repost(user)
                && newest.is_none_or(|n| compare_ids(id, n).is_gt())
            {
                newest = Some(id);
            }
            newest
        })
        .collect();
    out.reverse();
    out
}

/// 投稿を組み、本文を status の ID で突き合わせる。突き合わせられない投稿の本文は空のまま
pub fn build_posts(articles: &[DomArticle], contents: &[ArticleContent]) -> Vec<Post> {
    let newest = newest_from(contents);
    articles
        .iter()
        .filter_map(|a| {
            let id = a.id.clone()?;
            let author = a.author.as_deref().unwrap_or("").trim_start_matches('@');
            let matching = |nested: bool| {
                contents.iter().position(|c| {
                    (c.text == ArticleText::Nested) == nested && c.is_post(author, &id)
                })
            };
            let found = matching(false);
            if found.is_none() && matching(true).is_some() {
                return None;
            }
            let newer = found
                .and_then(|i| newest[i])
                .filter(|n| compare_ids(n, &id).is_gt());
            let found = found.map(|i| &contents[i]);
            let text = match found.map(|c| &c.text) {
                Some(ArticleText::Text(t)) => t.chars().take(MAX_TEXT_CHARS).collect(),
                _ => String::new(),
            };
            let order = if found.is_some_and(|c| c.may_be_repost(author)) {
                Order::Unknown
            } else if let Some(newer) = newer {
                Order::Group(newer.to_string())
            } else {
                Order::Own
            };
            Some(Post {
                id,
                text,
                author: a.author.as_ref().map(|u| Author {
                    user_name: Some(u.trim_start_matches('@').to_string()),
                    ..Author::default()
                }),
                order,
                ..Post::default()
            })
        })
        .collect()
}

/// 今の画面から投稿を拾う（表示範囲だけ）
pub fn collect(page: &CdpPage, cancel: &CancelSignal) -> Result<Vec<Post>, BrowserError> {
    let view = script::collect(page, &ScriptOptions::default(), cancel)?;
    let found = articles(&view.candidates);
    let contents = read_texts(page, cancel)?;
    Ok(build_posts(&found, &contents))
}

/// 画面の一覧の見分け: 入れ子でない article の、最初の status リンク（無いものは空）を上から並べたもの
pub(crate) fn signature(
    page: &CdpPage,
    cancel: &CancelSignal,
) -> Result<Vec<String>, BrowserError> {
    Ok(read_texts(page, cancel)?
        .into_iter()
        .filter(|c| c.text != ArticleText::Nested)
        .map(|c| c.links.into_iter().next().unwrap_or_default())
        .collect())
}

/// article ごとの中身（画面の `article` の順。窓の外のものも含む）
pub(crate) fn read_texts(
    page: &CdpPage,
    cancel: &CancelSignal,
) -> Result<Vec<ArticleContent>, BrowserError> {
    let value = page.evaluate(READ_TEXTS, cancel)?;
    let items = value.as_array().map(Vec::as_slice).unwrap_or_default();
    Ok(items.iter().map(content_of).collect())
}

fn content_of(item: &Value) -> ArticleContent {
    let text = if item["nested"] == true {
        ArticleText::Nested
    } else {
        match item["text"].as_str() {
            Some(text) => ArticleText::Text(text.to_string()),
            None => ArticleText::Missing,
        }
    };
    let links = item["links"].as_array().map(Vec::as_slice);
    ArticleContent {
        text,
        links: links
            .unwrap_or_default()
            .iter()
            .filter_map(Value::as_str)
            .map(str::to_string)
            .collect(),
        profile: item["profile"].as_str().map(str::to_string),
        social: item["social"] == true,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn article(author: &str) -> Candidate {
        Candidate {
            tag: "article".into(),
            author: Some(author.into()),
            ..Candidate::default()
        }
    }

    fn link(path: &str, host: Option<&str>) -> Candidate {
        Candidate {
            tag: "a".into(),
            in_article: true,
            href_path: Some(path.into()),
            href_host: host.map(str::to_string),
            ..Candidate::default()
        }
    }

    #[test]
    fn picks_the_authors_own_first_status_link_per_article() {
        assert_eq!(status_path("/alice/status/123"), Some(("alice", "123")));
        for no in [
            "/alice/status/123/photo/1",
            "/alice/status/x",
            "/alice",
            "alice/status/1",
            "//status/1",
            "/a/likes/1",
        ] {
            assert_eq!(status_path(no), None, "{no}");
        }
        let candidates = vec![
            article("@Alice"),
            link("/alice", None),
            link("/other/status/55", None),
            link("/alice/status/10/analytics", None),
            link("/alice/status/10", Some("evil.test")),
            link("/ALICE/status/10", None),
            link("/alice/status/9", None),
            article("@bob"),
            article("@carol"),
            link("/carol/status/7", None),
        ];
        let found = articles(&candidates);
        let ids: Vec<Option<&str>> = found.iter().map(|a| a.id.as_deref()).collect();
        assert_eq!(ids, [Some("10"), None, Some("7")]);
    }

    fn content(text: Value, path: &str, profile: &str) -> ArticleContent {
        content_of(&serde_json::json!({
            "nested": text == false, "links": [path], "profile": profile, "text": text,
        }))
    }

    #[test]
    fn a_conversation_takes_the_newest_id_that_follows_as_its_order() {
        let shown = ["300", "50", "200", "180"];
        let found: Vec<DomArticle> = shown
            .iter()
            .map(|id| DomArticle {
                author: Some("@alice".into()),
                id: Some((*id).into()),
            })
            .collect();
        let mut contents: Vec<ArticleContent> = shown
            .iter()
            .map(|id| content("t".into(), &format!("/alice/status/{id}"), "alice"))
            .collect();
        // 後ろにある引用（入れ子）とリポストの ID は数えない
        contents.push(content(false.into(), "/bob/status/999", "bob"));
        contents.push(content("t".into(), "/bob/status/998", "alice"));
        let orders: Vec<Order> = build_posts(&found, &contents)
            .into_iter()
            .map(|p| p.order)
            .collect();
        let expected = [
            Order::Own,
            Order::Group("200".into()),
            Order::Own,
            Order::Own,
        ];
        assert_eq!(orders, expected);
    }

    #[test]
    fn texts_are_matched_by_the_status_id_and_missing_fields_stay_empty() {
        let found = vec![
            DomArticle {
                author: Some("@alice".into()),
                id: Some("10".into()),
            },
            DomArticle {
                author: Some("@bob".into()),
                id: None,
            },
        ];
        // 窓の外の article が前にあっても、ID の合う本文を付ける
        let contents = [
            content("off screen".into(), "/carol/status/7", "carol"),
            content("hello".into(), "/Alice/status/10", "alice"),
        ];
        let posts = build_posts(&found, &contents);
        assert_eq!(posts.len(), 1);
        assert_eq!(
            (posts[0].text.as_str(), &posts[0].order),
            ("hello", &Order::Own)
        );
        assert_eq!(posts[0].created_at, None);
        assert_eq!(
            posts[0].author.as_ref().unwrap().user_name.as_deref(),
            Some("alice")
        );
        assert_eq!(posts[0].author.as_ref().unwrap().id, None);
        assert_eq!(build_posts(&found, &contents[..1])[0].text, "");
        assert_eq!(build_posts(&found, &[])[0].text, "");
        let nested = content(false.into(), "/alice/status/10", "alice");
        assert_eq!(build_posts(&found, &[nested]), []);
        // 別人の見出し（リポスト）の付いた投稿は、順を決められない
        let repost = content("x".into(), "/alice/status/10", "dave");
        assert_eq!(build_posts(&found, &[repost])[0].order, Order::Unknown);
    }
}
