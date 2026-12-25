//! タイムラインの DOM 方式の予備経路。ネットワークの応答本文が取れなかったときだけ使う。
//!
//! `page_script.js` の候補（article・投稿者・`/<user>/status/<数字>` へのリンク）から投稿 ID と投稿者を拾い、
//! 本文だけを定数の小さな評価（`article` ごとの `tweetText`。testid の無い画面では `lang` つきの本文の欄）で読む。利用者の入力は JS に埋め込まない。
//! 日時・投稿者 ID・表示名・返信/リポスト/引用の別は取れないので欠けたまま返す（`coverage.source` は `dom`）。
//! 広告は、X が付ける計測の印（`READ_TEXTS` の `ad`）で見分けて除く。印の無い画面では見分けられない。X の画面は表示範囲だけを DOM に残す（仮想化）ため、最初に見えている分だけを読み、画面は送らない。

use std::collections::BTreeMap;

use serde_json::Value;

use crate::browser::BrowserError;
use crate::browser::cancel::CancelSignal;
use crate::browser::page::CdpPage;
use crate::browser::script::{self, Candidate, ScriptOptions};
use crate::x::timeline::{Author, Order, Post, is_post_id};

/// 投稿本文の最大文字数（これを超える分は落とす）
const MAX_TEXT_CHARS: usize = 25_000;

/// article ごとの中身を返す定数の式。画面の外のものも含むので、候補（窓の中だけ）とは順番でなく status の ID で
/// 突き合わせる。`links` は入れ子の article を除く status へのリンク、`profile` は最初のプロフィールへのリンク、 `social` は見出しがあるか、`linked` はその見出しに利用者へのリンクがあるか（「リポストしました」には付き、固定投稿の
/// 「固定」には付かない）。引用など、別の article の中にあるものは `nested`。
/// `ad` は広告の印（article を包む `placementTracking` か、同じ枠の中の表示回数の計測）があるか。再生中の動画も
/// article の中に `placementTracking` を持つので、中のものは印にしない。ほかの投稿も入っている枠は見ない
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
  // この article だけの枠なら返す（入れ子の article は数えない）
  function ownBox(article, selector) {
    var box = article.closest(selector);
    if (!box) return null;
    var inside = box.querySelectorAll("article");
    for (var k = 0; k < inside.length; k++) {
      if (inside[k] !== article && !inside[k].parentElement.closest("article")) return null;
    }
    return box;
  }
  function isAd(article) {
    if (ownBox(article, '[data-testid="placementTracking"]')) return true;
    var cell = ownBox(article, '[data-testid="cellInnerDiv"]') || article;
    return !!cell.querySelector('[data-testid="top-impression-pixel"]');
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
      linked: !!header && (!!header.closest("a[href]") || !!header.querySelector("a[href]")),
      ad: !article.parentElement.closest("article") && isAd(article),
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
    linked: bool,
    pub ad: bool,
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

    /// 利用者へのリンクの無い見出しだけがある（固定投稿らしい）
    fn may_be_pinned(&self, author: &str) -> bool {
        self.social
            && !self.linked
            && self
                .profile
                .as_deref()
                .is_some_and(|p| p.eq_ignore_ascii_case(author))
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

/// 投稿を組み、本文を status の ID で突き合わせる。突き合わせられない投稿の本文は空のまま。画面の会話の組は
/// 分からないので、並び順は読んだ並び全体から決める（`listing`）
pub fn build_posts(articles: &[DomArticle], contents: &[ArticleContent]) -> Vec<Post> {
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
            let found = found.map(|i| &contents[i]);
            let text = match found.map(|c| &c.text) {
                Some(ArticleText::Text(t)) => t.chars().take(MAX_TEXT_CHARS).collect(),
                _ => String::new(),
            };
            let order = if found.is_some_and(|c| c.may_be_repost(author)) {
                Order::Unknown
            } else {
                Order::Own
            };
            Some(Post {
                pinned: found.is_some_and(|c| c.may_be_pinned(author)),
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

/// これまでに見た広告。最初の status リンク（無ければ空）ごとに、印のある数と、そのとき一緒に出ていた印の無い数。
/// X は描き直しの間、広告の印を外すことがあるので、1 回の読み取りの間は覚えておく
#[derive(Debug, Default)]
pub struct SeenAds(BTreeMap<String, (usize, usize)>);

impl SeenAds {
    /// 画面の中身のそれぞれが広告か。印が外れて増えた分は、前に見た広告の数まで広告とみなす（広告の枠ごと消えたときに、
    /// 同じ投稿の普通の方を広告と取り違えないよう、一緒に出ていた印の無い数は残す）
    fn mark(&mut self, contents: &[ArticleContent]) -> Vec<bool> {
        // リンクごとの、印のある数と無い数
        let mut now: BTreeMap<&str, (usize, usize)> = BTreeMap::new();
        for content in contents {
            if let Some(link) = ad_key(content) {
                let (ads, others) = now.entry(link).or_default();
                *(if content.ad { ads } else { others }) += 1;
            }
        }
        let mut lost: BTreeMap<&str, usize> = BTreeMap::new();
        for (link, (ads, others)) in now {
            let seen = self.0.entry(link.to_string()).or_default();
            if ads > seen.0 {
                *seen = (ads, others);
            } else if ads == seen.0 {
                seen.1 = seen.1.max(others);
            }
            lost.insert(link, (seen.0 - ads).min(others.saturating_sub(seen.1)));
        }
        contents
            .iter()
            .map(|c| {
                let left = ad_key(c).filter(|_| !c.ad);
                let left = left.and_then(|link| lost.get_mut(link));
                c.ad || left.is_some_and(|n| {
                    let ad = *n > 0;
                    *n = n.saturating_sub(1);
                    ad
                })
            })
            .collect()
    }
}

/// 広告を数える単位（入れ子のものは一覧の 1 件ではない）
fn ad_key(content: &ArticleContent) -> Option<&str> {
    let top = content.text != ArticleText::Nested;
    top.then(|| content.links.first().map_or("", String::as_str))
}

/// 一覧の投稿 1 件か（status リンクの無い article は投稿ではない）
fn is_listed(content: &ArticleContent) -> bool {
    ad_key(content).is_some_and(|link| !link.is_empty())
}

/// 今の画面から投稿を拾う（表示範囲だけ。広告も含む）
pub fn collect(page: &CdpPage, cancel: &CancelSignal) -> Result<Vec<Post>, BrowserError> {
    let view = script::collect(page, &ScriptOptions::default(), cancel)?;
    let contents = read_texts(page, cancel)?;
    Ok(build_posts(&articles(&view.candidates), &contents))
}

/// 今の画面から、広告を除いた投稿を拾う（表示範囲だけ）
pub fn collect_without_ads(
    page: &CdpPage,
    ads: &mut SeenAds,
    cancel: &CancelSignal,
) -> Result<Vec<Post>, BrowserError> {
    let view = script::collect(page, &ScriptOptions::default(), cancel)?;
    let contents = read_texts(page, cancel)?;
    let posts = build_posts(&articles(&view.candidates), &contents);
    Ok(without_ads(posts, &contents, &ads.mark(&contents)))
}

/// 広告としてだけ出ている投稿を除く
fn without_ads(mut posts: Vec<Post>, contents: &[ArticleContent], ads: &[bool]) -> Vec<Post> {
    posts.retain(|p| {
        let mut shown = contents.iter().zip(ads).filter(|(c, _)| shows(c, p));
        shown.clone().next().is_none() || shown.any(|(_, ad)| !ad)
    });
    posts
}

/// 今の画面の投稿を、描画されている一覧の始めから続いている分だけ拾い、その間にあった広告の数と一緒に返す。候補に無い
/// 投稿（窓の外・投稿者を読めないもの）が出たら、その手前までにする（間の投稿を黙って抜かさない）
pub fn collect_from_top(
    page: &CdpPage,
    ads: &mut SeenAds,
    cancel: &CancelSignal,
) -> Result<(Vec<Post>, usize), BrowserError> {
    let view = script::collect(page, &ScriptOptions::default(), cancel)?;
    let contents = read_texts(page, cancel)?;
    let marks = ads.mark(&contents);
    Ok(from_top(&articles(&view.candidates), contents, &marks))
}

/// 入れ子でない article `content` が `post` を表しているか
fn shows(content: &ArticleContent, post: &Post) -> bool {
    let author = post.author.as_ref().and_then(|a| a.user_name.as_deref());
    content.text != ArticleText::Nested && content.is_post(author.unwrap_or(""), &post.id)
}

/// 描画されている一覧の始めから続いている投稿と、その間の広告の数。status リンクの無い article は投稿に数えない（広告なら広告の数に入れる）
fn from_top(
    articles: &[DomArticle],
    contents: Vec<ArticleContent>,
    ads: &[bool],
) -> (Vec<Post>, usize) {
    let (mut kept, mut skipped) = (Vec::new(), Vec::new());
    for (content, ad) in contents.into_iter().zip(ads) {
        if *ad {
            // 手前にある投稿の数
            skipped.push(kept.iter().filter(|c| is_listed(c)).count());
        } else {
            kept.push(content);
        }
    }
    // 広告の中身を除いてから組むので、同じ投稿の広告の見出しや本文は混ざらない
    let shown = build_posts(articles, &kept);
    let posts: Vec<Post> = kept
        .iter()
        .filter(|c| is_listed(c))
        .map_while(|c| shown.iter().find(|p| shows(c, p)).cloned())
        .collect();
    let skipped = skipped.iter().filter(|before| **before <= posts.len());
    let skipped = skipped.count();
    (posts, skipped)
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
        linked: item["linked"] == true,
        ad: item["ad"] == true,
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
        // 一覧の始めから続いている分だけを使う。入れ子と、リンクの無いものは数えない
        let mut no_link = contents[0].clone();
        no_link.links.clear();
        let nested = content(false.into(), "/bob/status/9", "bob");
        let after = [no_link, nested, contents[1].clone(), contents[0].clone()];
        for (contents, kept) in [(&after[..], 1), (&contents, 0)] {
            let ads = vec![false; contents.len()];
            let (posts, skipped) = from_top(&found, contents.to_vec(), &ads);
            assert_eq!((posts.len(), skipped), (kept, 0));
        }
        // 別人の見出し（リポスト）の付いた投稿は、順を決められない
        let mut pinned = content("x".into(), "/alice/status/10", "alice");
        for (social, linked, expected) in [
            (false, false, (false, Order::Own)),
            (true, true, (false, Order::Unknown)),
            // 固定投稿の見出し。一覧の先頭かは、並びへ足すときに見る
            (true, false, (true, Order::Unknown)),
        ] {
            (pinned.social, pinned.linked) = (social, linked);
            let post = build_posts(&found, &[pinned.clone()]).remove(0);
            assert_eq!((post.pinned, post.order), expected);
        }
        let repost = content("x".into(), "/alice/status/10", "dave");
        assert_eq!(build_posts(&found, &[repost])[0].order, Order::Unknown);
    }
    /// 広告は数えて除き、投稿の並びは広告で途切れない。印が外れても覚えていて、同じ投稿の普通の方は残す
    #[test]
    fn ads_are_counted_and_left_out() {
        let shown = |id: u32, ad: bool| {
            content_of(&serde_json::json!({
                "links": [format!("/alice/status/{id}")], "profile": "alice", "text": id.to_string(), "ad": ad,
            }))
        };
        let read = |ads: &mut SeenAds, screen: &[(u32, bool)]| {
            let found: Vec<DomArticle> = screen
                .iter()
                .map(|(id, _)| DomArticle {
                    author: Some("@alice".into()),
                    id: Some(id.to_string()),
                })
                .collect();
            let contents: Vec<_> = screen.iter().map(|(id, ad)| shown(*id, *ad)).collect();
            let marks = ads.mark(&contents);
            let left = without_ads(build_posts(&found, &contents), &contents, &marks);
            let (posts, skipped) = from_top(&found, contents, &marks);
            let ids = |posts: Vec<Post>| posts.into_iter().map(|p| p.id).collect::<Vec<_>>();
            (ids(posts), skipped, ids(left))
        };
        let own = |ids: &[&str]| ids.iter().map(|id| (*id).to_string()).collect::<Vec<_>>();
        let mut ads = SeenAds::default();
        let screen = [(9, false), (5, true), (8, false), (4, true)];
        let expected = (own(&["9", "8"]), 2, own(&["9", "8"]));
        assert_eq!(read(&mut ads, &screen), expected);
        // 描き直しの間、印が外れている
        assert_eq!(read(&mut ads, &screen.map(|(id, _)| (id, false))), expected);
        // 広告と同じ投稿が、一覧の本来の位置にもある
        let both = [(5, true), (9, false), (5, false)];
        let (posts, skipped, _) = read(&mut ads, &both);
        assert_eq!((posts, skipped), (own(&["9", "5"]), 1));
        // 広告の枠ごと消えても、普通の方は残る
        let (posts, skipped, left) = read(&mut ads, &[(9, false), (5, false)]);
        assert_eq!(
            (posts, skipped, left),
            (own(&["9", "5"]), 0, own(&["9", "5"]))
        );
        // 広告しか無い画面
        assert_eq!(read(&mut ads, &[(5, true)]), (vec![], 1, vec![]));
    }
}
