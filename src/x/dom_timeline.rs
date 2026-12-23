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
use crate::x::timeline::{Author, Post, is_post_id};

/// 投稿本文の最大文字数（これを超える分は落とす）
const MAX_TEXT_CHARS: usize = 25_000;

/// article ごとに本文を返す定数の式（`article` の順に、本文か `null`。引用など、別の article の中にあるものは `false`）
const READ_TEXTS: &str = r#"(function () {
  var out = [];
  var articles = document.querySelectorAll("article");
  for (var i = 0; i < articles.length; i++) {
    if (articles[i].parentElement.closest("article")) { out.push(false); continue; }
    var t = articles[i].querySelector('[data-testid="tweetText"]');
    if (!t) {
      var found = articles[i].querySelectorAll('div[dir="auto"][lang]');
      for (var k = 0; k < found.length && !t; k++) if (found[k].closest("article") === articles[i]) t = found[k];
    }
    out.push(t ? String(t.innerText || "").slice(0, 25000) : null);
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

/// article と本文の対応から投稿を組む。本文の個数が合わなければ本文は付けない
pub fn build_posts(articles: &[DomArticle], texts: Option<&[ArticleText]>) -> Vec<Post> {
    let texts = texts.filter(|t| t.len() == articles.len());
    articles
        .iter()
        .enumerate()
        .filter_map(|(i, a)| {
            let id = a.id.clone()?;
            let text = match texts.map(|t| &t[i]) {
                Some(ArticleText::Nested) => return None,
                Some(ArticleText::Text(t)) => t.chars().take(MAX_TEXT_CHARS).collect(),
                Some(ArticleText::Missing) | None => String::new(),
            };
            Some(Post {
                id,
                text,
                author: a.author.as_ref().map(|u| Author {
                    user_name: Some(u.trim_start_matches('@').to_string()),
                    ..Author::default()
                }),
                ..Post::default()
            })
        })
        .collect()
}

/// 今の画面から投稿を拾う（表示範囲だけ）
pub fn collect(page: &CdpPage, cancel: &CancelSignal) -> Result<Vec<Post>, BrowserError> {
    let view = script::collect(page, &ScriptOptions::default(), cancel)?;
    let found = articles(&view.candidates);
    let texts = read_texts(page, cancel)?;
    Ok(build_posts(&found, Some(&texts)))
}

/// article ごとの本文（画面の `article` の順）
pub(crate) fn read_texts(
    page: &CdpPage,
    cancel: &CancelSignal,
) -> Result<Vec<ArticleText>, BrowserError> {
    let value = page.evaluate(READ_TEXTS, cancel)?;
    let items = value.as_array().map(Vec::as_slice).unwrap_or_default();
    Ok(items
        .iter()
        .map(|item| match item {
            Value::String(text) => ArticleText::Text(text.clone()),
            Value::Bool(false) => ArticleText::Nested,
            _ => ArticleText::Missing,
        })
        .collect())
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

    #[test]
    fn missing_fields_stay_empty_and_texts_need_matching_counts() {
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
        let texts = vec![ArticleText::Text("hello".into()), ArticleText::Missing];
        let posts = build_posts(&found, Some(&texts));
        assert_eq!(posts.len(), 1);
        assert_eq!(posts[0].text, "hello");
        assert_eq!(posts[0].created_at, None);
        assert_eq!(
            posts[0].author.as_ref().unwrap().user_name.as_deref(),
            Some("alice")
        );
        assert_eq!(posts[0].author.as_ref().unwrap().id, None);
        assert_eq!(build_posts(&found, Some(&texts[..1]))[0].text, "");
        assert_eq!(build_posts(&found, None)[0].text, "");
        assert_eq!(
            build_posts(&found, Some(&[ArticleText::Nested, ArticleText::Missing])),
            []
        );
    }
}
