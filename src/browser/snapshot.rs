//! 画面構造の伏字と折り畳み（AI の `browser_snapshot` 用。設計 §5）。
//!
//! 入力は `script::PageView`（ページ内スクリプトが集めた候補）。出力は参照番号付きの項目の並びと、その文字列表現。
//! - article は本文を出さず `[post @user]` 1 項目に畳む（中の要素は出さない）
//! - password の値は `(masked)`。メールアドレス・電話番号・5 桁以上の数字・トークン状の文字列は印へ置換
//! - ダイアログ・alert・sheetDialog・ボタンの名前は 300 文字、それ以外の名前は 120 文字、値は 200 文字で切る
//!   （伏字を先に行い、その後で切る。切る位置でトークンの一部が残らないようにするため）
//! - href はパスだけ（スキーム・ホスト・クエリ・断片を落とす）
//! - 最大 300 項目
//!
//! 出力形式は 1 項目 1 行のフラットなテキスト。ページ内の入れ子は集めていない（候補は文書順の平らな一覧）ため、
//! 字下げで構造を表せず、領域は `(dialog)` のような印で示す。参照番号は `Snapshot::items[n].candidate`
//! （`PageView::candidates` の添字）へ結び付き、S9 が参照番号から要素を引くのに使う。

use std::sync::LazyLock;

use regex::{Captures, Regex};
use serde::Serialize;

use super::script::{Candidate, PageView};

/// 1 回の snapshot に出す項目の最大数
pub const MAX_ITEMS: usize = 300;
const LONG_NAME_CHARS: usize = 300;
const SHORT_NAME_CHARS: usize = 120;
const VALUE_CHARS: usize = 200;

// 全角の英数字・「＠」・「．」も対象にする（全角のメールアドレス）
static EMAIL: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(
        r"[A-Za-z0-9０-９Ａ-Ｚａ-ｚ._%+\-]+[@＠][A-Za-z0-9０-９Ａ-Ｚａ-ｚ\-]+(?:[.．][A-Za-z0-9０-９Ａ-Ｚａ-ｚ\-]+)*[.．][A-Za-zＡ-Ｚａ-ｚ]{2,}",
    )
    .expect("regex")
});
static JWT_LIKE: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r"[A-Za-z0-9_\-]{10,}\.[A-Za-z0-9_\-]{10,}\.[A-Za-z0-9_\-]{10,}").expect("regex")
});
// base64（`+/=`）・URL 符号化（`%`）の秘密も 1 つの連なりとして見る
static TOKEN_RUN: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"[A-Za-z0-9_\-+/=%]{20,}").expect("regex"));
static PHONE: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"\+?\d[\d ().\-]{7,}\d").expect("regex"));
static LONG_NUMBER: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"\d{5,}").expect("regex"));

/// 電話番号とみなす最小の桁数（日付 `2026-11-29` などを巻き込まないため）
const PHONE_MIN_DIGITS: usize = 9;
/// 数字を含まなくても、この長さ以上の英数字の連なりはトークンとみなす
const TOKEN_ANY_MIN: usize = 32;

/// 文字列の機微な部分を印へ置き換える（切り詰めはしない）
pub fn redact(text: &str) -> String {
    let s = EMAIL.replace_all(text, "[email]");
    let s = JWT_LIKE.replace_all(&s, "[token]");
    let s = TOKEN_RUN.replace_all(&s, |caps: &Captures| {
        let run = &caps[0];
        let has_digit = run.bytes().any(|b| b.is_ascii_digit());
        let has_letter = run.bytes().any(|b| b.is_ascii_alphabetic());
        if (has_digit && has_letter) || run.len() >= TOKEN_ANY_MIN {
            "[token]".to_string()
        } else {
            run.to_string()
        }
    });
    let s = PHONE.replace_all(&s, |caps: &Captures| {
        // 全角数字も数える（`\d` は Unicode の数字に一致する）
        let digits = caps[0].chars().filter(|c| c.is_numeric()).count();
        if digits >= PHONE_MIN_DIGITS {
            "[phone]".to_string()
        } else {
            caps[0].to_string()
        }
    });
    LONG_NUMBER.replace_all(&s, "[number]").into_owned()
}

/// 空白をまとめ、`max` 文字（コードポイント）で切る。切ったら末尾に `…`
fn one_line_clip(text: &str, max: usize) -> String {
    let joined = text.split_whitespace().collect::<Vec<_>>().join(" ");
    if joined.chars().count() <= max {
        return joined;
    }
    let mut out: String = joined.chars().take(max).collect();
    out.push('…');
    out
}

/// 伏字 → 1 行化 → 切り詰め
fn clean(text: &str, max: usize) -> String {
    one_line_clip(&redact(text), max)
}

/// パスの伏字: `/` で区切った部分ごとに伏字にする（`/` をトークンの文字に数えて、パス全体が `[token]` にならないように）
fn clean_path(path: &str, max: usize) -> String {
    let redacted = path
        .split('/')
        .map(|segment| {
            // 数字だけの部分（投稿 ID など）は電話番号ではなく数として伏せる
            if segment.chars().count() >= 5 && segment.chars().all(char::is_numeric) {
                "[number]".to_string()
            } else {
                redact(segment)
            }
        })
        .collect::<Vec<_>>()
        .join("/");
    one_line_clip(&redacted, max)
}

/// リンク先をパスだけにする（スキーム・ホスト・クエリ・断片を落とす）
pub fn href_path(raw: &str) -> String {
    let rest = match raw.split_once("://") {
        Some((_, after)) => after.find('/').map_or("", |i| &after[i..]),
        None => raw,
    };
    let end = rest.find(['?', '#']).unwrap_or(rest.len());
    rest[..end].to_string()
}

/// 画面構造の 1 項目
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct Item {
    /// 参照番号（1 始まり）
    #[serde(rename = "ref")]
    pub reference: u32,
    /// `PageView::candidates` の添字
    #[serde(skip)]
    pub candidate: usize,
    /// 役割。名前だけの要素は `text`、投稿は `post`
    pub role: String,
    pub name: String,
    pub value: Option<String>,
    /// `disabled`・`checked`・`unchecked`・`expanded`・`collapsed`・`selected`・`focused`
    pub states: Vec<&'static str>,
    /// `dialog`・`alert`・`sheet`・`composer`
    pub region: Option<&'static str>,
    /// リンク先のパス（外部ホストは `(external)`）
    pub href: Option<String>,
}

/// 画面構造
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct Snapshot {
    pub host: String,
    pub path: String,
    pub items: Vec<Item>,
    /// 上限（300）かページ内スクリプトの上限で項目を落とした
    pub truncated: bool,
}

/// 項目にしない役割（構造だけで、操作にも読み取りにも要らない）
fn is_structural(role: &str) -> bool {
    matches!(
        role,
        "list"
            | "listitem"
            | "group"
            | "row"
            | "cell"
            | "columnheader"
            | "form"
            | "img"
            | "main"
            | "banner"
    )
}

fn region_of(c: &Candidate) -> Option<&'static str> {
    if c.in_sheet {
        Some("sheet")
    } else if c.in_alert {
        Some("alert")
    } else if c.in_dialog {
        Some("dialog")
    } else if c.in_composer {
        Some("composer")
    } else {
        None
    }
}

fn name_limit(c: &Candidate) -> usize {
    let long = matches!(
        c.role.as_str(),
        "button" | "dialog" | "alertdialog" | "alert" | "status"
    ) || c.in_dialog
        || c.in_alert
        || c.in_sheet;
    if long {
        LONG_NAME_CHARS
    } else {
        SHORT_NAME_CHARS
    }
}

fn states_of(c: &Candidate) -> Vec<&'static str> {
    let mut out = Vec::new();
    if c.disabled {
        out.push("disabled");
    }
    match c.checked {
        Some(true) => out.push("checked"),
        Some(false) => out.push("unchecked"),
        None => {}
    }
    match c.expanded {
        Some(true) => out.push("expanded"),
        Some(false) => out.push("collapsed"),
        None => {}
    }
    if c.selected == Some(true) {
        out.push("selected");
    }
    if c.focused {
        out.push("focused");
    }
    out
}

fn value_of(c: &Candidate) -> Option<String> {
    if c.input_type == "password" {
        return Some("(masked)".to_string());
    }
    c.value.as_deref().map(|v| clean(v, VALUE_CHARS))
}

fn href_of(c: &Candidate) -> Option<String> {
    if c.href_host.is_some() {
        return Some("(external)".to_string());
    }
    c.href_path
        .as_deref()
        .filter(|p| !p.is_empty())
        .map(|p| clean_path(&href_path(p), SHORT_NAME_CHARS))
}

/// 1 つの候補を項目にする。出さない候補は `None`
fn item_of(c: &Candidate) -> Option<Item> {
    if !c.visible {
        return None;
    }
    if c.role == "article" {
        let name = c
            .author
            .as_deref()
            .map(|a| clean(a, SHORT_NAME_CHARS))
            .unwrap_or_default();
        return Some(Item {
            reference: 0,
            candidate: c.idx,
            role: "post".to_string(),
            name,
            value: None,
            states: Vec::new(),
            region: None,
            href: None,
        });
    }
    // 投稿の中の要素、投稿を含む要素（タイムラインの枠・投稿を載せたダイアログ）は出さない（本文を出さないため）
    if c.in_article || c.contains_article || is_structural(&c.role) {
        return None;
    }
    let name = clean(&c.name, name_limit(c));
    let value = value_of(c);
    if c.role.is_empty() && name.is_empty() {
        return None;
    }
    Some(Item {
        reference: 0,
        candidate: c.idx,
        role: if c.role.is_empty() {
            "text".to_string()
        } else {
            c.role.clone()
        },
        name,
        value,
        states: states_of(c),
        region: region_of(c),
        href: href_of(c),
    })
}

/// 画面構造を作る（参照番号は出力順に 1 から）。`candidate` は `view.candidates` の添字
pub fn build(view: &PageView) -> Snapshot {
    let mut items = Vec::new();
    let mut truncated = view.truncated;
    for (index, c) in view.candidates.iter().enumerate() {
        let Some(mut item) = item_of(c) else { continue };
        if items.len() >= MAX_ITEMS {
            truncated = true;
            break;
        }
        item.candidate = index;
        item.reference = u32::try_from(items.len() + 1).unwrap_or(u32::MAX);
        items.push(item);
    }
    Snapshot {
        host: clean(&view.page.host, SHORT_NAME_CHARS),
        path: clean_path(&href_path(&view.page.path), SHORT_NAME_CHARS),
        items,
        truncated,
    }
}

fn quote(s: &str) -> String {
    format!("\"{}\"", s.replace('\\', "\\\\").replace('"', "\\\""))
}

/// 1 項目の行
fn render_item(item: &Item) -> String {
    if item.role == "post" {
        return if item.name.is_empty() {
            format!("[{}] [post]", item.reference)
        } else {
            format!("[{}] [post {}]", item.reference, item.name)
        };
    }
    let mut line = format!("[{}] {}", item.reference, item.role);
    if !item.name.is_empty() {
        line.push(' ');
        line.push_str(&quote(&item.name));
    }
    if let Some(value) = &item.value {
        line.push_str(" value=");
        line.push_str(&quote(value));
    }
    if !item.states.is_empty() {
        line.push_str(&format!(" {{{}}}", item.states.join(" ")));
    }
    if let Some(region) = item.region {
        line.push_str(&format!(" ({region})"));
    }
    if let Some(href) = &item.href {
        line.push_str(&format!(" -> {href}"));
    }
    line
}

/// AI へ返す文字列（先頭にページ、続けて 1 項目 1 行）
pub fn render_text(snapshot: &Snapshot) -> String {
    let mut out = format!("page: {}{}\n", snapshot.host, snapshot.path);
    for item in &snapshot.items {
        out.push_str(&render_item(item));
        out.push('\n');
    }
    if snapshot.truncated {
        out.push_str("(truncated: more elements exist than are listed)\n");
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::browser::script::PageInfo;

    fn view(candidates: Vec<Candidate>) -> PageView {
        PageView {
            page: PageInfo {
                host: "x.com".into(),
                path: "/home".into(),
                ..PageInfo::default()
            },
            truncated: false,
            post_buttons: Vec::new(),
            candidates: candidates
                .into_iter()
                .enumerate()
                .map(|(i, mut c)| {
                    c.idx = i;
                    c.visible = true;
                    c
                })
                .collect(),
        }
    }

    fn cand(role: &str, name: &str) -> Candidate {
        Candidate {
            role: role.into(),
            name: name.into(),
            ..Candidate::default()
        }
    }

    #[test]
    fn redact_masks_sensitive_strings() {
        assert_eq!(
            redact("mail me: a.b+c@example.co.jp now"),
            "mail me: [email] now"
        );
        assert_eq!(
            redact("call +81 90-1234-5678 please"),
            "call [phone] please"
        );
        assert_eq!(redact("code 123456 here"), "code [number] here");
        assert_eq!(redact("code 1234 here"), "code 1234 here");
        assert_eq!(redact("on 2026-11-29"), "on 2026-11-29");
        assert_eq!(redact("key sk_live_abc123def456ghi789jkl"), "key [token]");
        assert_eq!(redact("abcdefghijklmnopqrstuvwxyzabcdefgh"), "[token]");
        assert_eq!(redact("abcdefghijklmnopqrst"), "abcdefghijklmnopqrst");
        assert_eq!(
            redact("eyJhbGciOiJIUzI1NiJ9.eyJzdWIiOiIxMjM0NTY3ODkwIn0.SflKxwRJSMeKKF2QT4fw"),
            "[token]"
        );
        assert_eq!(
            redact("Follow @someone and Post"),
            "Follow @someone and Post"
        );
    }

    #[test]
    fn paths_are_redacted_per_segment() {
        assert_eq!(
            clean_path("/someone/status/1234567890123456789", 120),
            "/someone/status/[number]"
        );
        assert_eq!(
            clean_path("/settings/account/personalization", 120),
            "/settings/account/personalization"
        );
    }

    #[test]
    fn redact_covers_base64_url_encoding_and_full_width_forms() {
        assert_eq!(redact("key abcd+efgh/ijkl=mnop%2Bqrstuv"), "key [token]");
        assert_eq!(
            redact("連絡 ａｂｃ＠ｅｘａｍｐｌｅ．ｃｏｍ まで"),
            "連絡 [email] まで"
        );
        assert_eq!(redact("mail a＠example.com"), "mail [email]");
        assert_eq!(redact("番号 １２３４５６７"), "番号 [number]");
        assert_eq!(redact("tel ０９０-１２３４-５６７８"), "tel [phone]");
    }

    #[test]
    fn elements_that_hold_a_post_are_not_listed() {
        let mut cell = cand("", "");
        cell.contains_article = true;
        cell.name = "the post body".into();
        let mut dialog = cand("dialog", "body of a quoted post");
        dialog.contains_article = true;
        dialog.in_dialog = true;
        let snap = build(&view(vec![cell, dialog, cand("button", "Close")]));
        assert_eq!(
            render_text(&snap),
            "page: x.com/home\n[1] button \"Close\"\n"
        );
    }

    #[test]
    fn href_keeps_only_the_path() {
        assert_eq!(href_path("/home?x=1#top"), "/home");
        assert_eq!(href_path("https://example.com/a/b?token=abc"), "/a/b");
        assert_eq!(href_path("https://example.com"), "");
        assert_eq!(href_path("/i/flow/login"), "/i/flow/login");
    }

    #[test]
    fn articles_fold_to_a_post_marker_and_hide_their_contents() {
        let mut article = cand("article", "");
        article.tag = "article".into();
        article.author = Some("@alice".into());
        let mut inner = cand("link", "secret post body");
        inner.in_article = true;
        inner.author = Some("@alice".into());
        let snap = build(&view(vec![article, inner, cand("button", "Post")]));
        assert_eq!(snap.items.len(), 2);
        assert_eq!(
            render_text(&snap),
            "page: x.com/home\n[1] [post @alice]\n[2] button \"Post\"\n"
        );
    }

    #[test]
    fn password_values_are_masked_and_values_are_redacted() {
        let mut pw = cand("textbox", "Password");
        pw.input_type = "password".into();
        pw.value = Some("hunter2".into());
        let mut mail = cand("textbox", "Phone, email, or username");
        mail.value = Some("me@example.com".into());
        let snap = build(&view(vec![pw, mail]));
        assert_eq!(snap.items[0].value.as_deref(), Some("(masked)"));
        assert_eq!(snap.items[1].value.as_deref(), Some("[email]"));
        // password は値が空・未取得でも (masked)
        let mut empty = cand("textbox", "Password");
        empty.input_type = "password".into();
        let snap = build(&view(vec![empty]));
        assert_eq!(snap.items[0].value.as_deref(), Some("(masked)"));
    }

    #[test]
    fn long_names_are_cut_by_kind_after_redaction() {
        let long = "word ".repeat(100);
        let mut dialog = cand("dialog", &long);
        dialog.in_dialog = true;
        let button = cand("button", &long);
        let link = cand("link", &long);
        let snap = build(&view(vec![dialog, button, link]));
        assert_eq!(snap.items[0].name.chars().count(), 301);
        assert_eq!(snap.items[1].name.chars().count(), 301);
        assert_eq!(snap.items[2].name.chars().count(), 121);
        assert!(snap.items[0].name.ends_with('…'));
    }

    #[test]
    fn token_split_by_the_limit_is_redacted_first() {
        // 切り詰めの位置にトークンが跨っても、先に伏字にするので一部が残らない
        let name = format!("{} {}", "a ".repeat(58), "A1b2C3d4E5f6G7h8I9j0K1");
        let snap = build(&view(vec![cand("link", &name)]));
        assert!(!snap.items[0].name.contains("A1b2"));
    }

    #[test]
    fn items_are_numbered_capped_and_marked_truncated() {
        let many: Vec<Candidate> = (0..350).map(|i| cand("button", &format!("b{i}"))).collect();
        let snap = build(&view(many));
        assert_eq!(snap.items.len(), MAX_ITEMS);
        assert!(snap.truncated);
        assert_eq!(snap.items[299].reference, 300);
        assert_eq!(snap.items[299].candidate, 299);
        assert!(render_text(&snap).ends_with("(truncated: more elements exist than are listed)\n"));
    }

    #[test]
    fn states_regions_and_hrefs_are_rendered() {
        let mut link = cand("link", "Home");
        link.href_path = Some("/home".into());
        let mut ext = cand("link", "Out");
        ext.href_path = Some("/x".into());
        ext.href_host = Some("example.com".into());
        let mut sw = cand("switch", "Alerts");
        sw.checked = Some(false);
        sw.in_sheet = true;
        sw.disabled = true;
        let text = render_text(&build(&view(vec![link, ext, sw])));
        assert!(text.contains("[1] link \"Home\" -> /home\n"));
        assert!(text.contains("[2] link \"Out\" -> (external)\n"));
        assert!(text.contains("[3] switch \"Alerts\" {disabled unchecked} (sheet)\n"));
    }

    #[test]
    fn invisible_structural_and_empty_candidates_are_dropped() {
        let mut hidden = cand("button", "ghost");
        hidden.visible = false;
        let mut v = view(vec![
            cand("list", ""),
            cand("", ""),
            cand("", "Nothing here"),
            cand("button", "ok"),
        ]);
        v.candidates.push(Candidate { idx: 4, ..hidden });
        let snap = build(&v);
        let roles: Vec<&str> = snap.items.iter().map(|i| i.role.as_str()).collect();
        assert_eq!(roles, ["text", "button"]);
    }

    /// 1 候補だけの画面を作り、その項目の行（ページの行を除く）を返す
    fn line_of(c: Candidate) -> String {
        let text = render_text(&build(&view(vec![c])));
        text.strip_prefix("page: x.com/home\n")
            .unwrap_or(&text)
            .to_string()
    }

    fn item_of_only(c: Candidate) -> Option<Item> {
        build(&view(vec![c])).items.into_iter().next()
    }

    mod item_of {
        use super::*;

        #[test]
        fn an_article_without_an_author_is_an_unnamed_post() {
            let mut article = cand("article", "");
            article.tag = "article".into();
            assert_eq!(
                item_of_only(article),
                Some(Item {
                    reference: 1,
                    candidate: 0,
                    role: "post".into(),
                    name: String::new(),
                    value: None,
                    states: Vec::new(),
                    region: None,
                    href: None,
                })
            );
        }

        #[test]
        fn an_article_author_is_redacted() {
            let mut article = cand("article", "");
            article.author = Some("mail a@example.com".into());
            assert_eq!(
                item_of_only(article).map(|i| i.name),
                Some("mail [email]".into())
            );
        }

        #[test]
        fn an_invisible_article_is_dropped() {
            let mut article = cand("article", "");
            article.author = Some("@alice".into());
            let mut v = view(vec![article]);
            v.candidates[0].visible = false;
            assert_eq!(build(&v).items, Vec::new());
        }

        #[test]
        fn a_nameless_element_with_a_role_keeps_its_role() {
            assert_eq!(
                item_of_only(cand("textbox", "")).map(|i| i.role),
                Some("textbox".into())
            );
        }

        #[test]
        fn a_roleless_named_element_is_text() {
            assert_eq!(
                item_of_only(cand("", "Nothing here")).map(|i| i.role),
                Some("text".into())
            );
        }

        #[test]
        fn a_name_is_redacted() {
            let c = cand("link", "call 123456 now");
            assert_eq!(
                item_of_only(c).map(|i| i.name),
                Some("call [number] now".into())
            );
        }

        #[test]
        fn a_name_is_joined_onto_one_line() {
            let c = cand("link", "a\n  b\tc");
            assert_eq!(item_of_only(c).map(|i| i.name), Some("a b c".into()));
        }

        #[test]
        fn a_name_of_exactly_the_short_limit_is_not_cut() {
            let name = format!("{}abcdefgh", "abcdefg ".repeat(14));
            assert_eq!(name.chars().count(), 120);
            let item = item_of_only(cand("link", &name));
            assert_eq!(item.map(|i| i.name), Some(name));
        }

        #[test]
        fn a_name_one_character_over_the_short_limit_is_cut() {
            let name = format!("{}abcdefghi", "abcdefg ".repeat(14));
            let expected = format!("{}abcdefgh…", "abcdefg ".repeat(14));
            let item = item_of_only(cand("link", &name));
            assert_eq!(item.map(|i| i.name), Some(expected));
        }

        #[test]
        fn status_alert_and_alert_dialog_names_use_the_long_limit() {
            let long = "word ".repeat(100);
            let counts: Vec<usize> = ["status", "alert", "alertdialog"]
                .iter()
                .filter_map(|role| item_of_only(cand(role, &long)))
                .map(|i| i.name.chars().count())
                .collect();
            assert_eq!(counts, vec![301, 301, 301]);
        }

        #[test]
        fn a_name_inside_an_alert_uses_the_long_limit() {
            let long = "word ".repeat(100);
            let mut c = cand("link", &long);
            c.in_alert = true;
            assert_eq!(item_of_only(c).map(|i| i.name.chars().count()), Some(301));
        }

        #[test]
        fn a_name_inside_a_sheet_uses_the_long_limit() {
            let long = "word ".repeat(100);
            let mut c = cand("link", &long);
            c.in_sheet = true;
            assert_eq!(item_of_only(c).map(|i| i.name.chars().count()), Some(301));
        }

        #[test]
        fn a_value_is_redacted() {
            let mut c = cand("textbox", "Email");
            c.value = Some("me@example.com".into());
            assert_eq!(
                item_of_only(c).and_then(|i| i.value),
                Some("[email]".into())
            );
        }

        #[test]
        fn a_value_is_cut_at_two_hundred_characters() {
            let mut c = cand("textbox", "Bio");
            c.value = Some("ab ".repeat(100));
            assert_eq!(
                item_of_only(c)
                    .and_then(|i| i.value)
                    .map(|v| v.chars().count()),
                Some(201)
            );
        }

        #[test]
        fn an_element_without_a_value_has_none() {
            assert_eq!(
                item_of_only(cand("textbox", "Bio")).map(|i| i.value),
                Some(None)
            );
        }

        #[test]
        fn a_password_without_a_value_is_masked() {
            let mut c = cand("textbox", "Password");
            c.input_type = "password".into();
            assert_eq!(
                item_of_only(c).and_then(|i| i.value),
                Some("(masked)".into())
            );
        }

        #[test]
        fn every_state_is_listed_in_a_fixed_order() {
            let mut c = cand("button", "Menu");
            c.disabled = true;
            c.checked = Some(true);
            c.expanded = Some(false);
            c.selected = Some(true);
            c.focused = true;
            assert_eq!(
                item_of_only(c).map(|i| i.states),
                Some(vec![
                    "disabled",
                    "checked",
                    "collapsed",
                    "selected",
                    "focused"
                ])
            );
        }

        #[test]
        fn expanded_is_listed_when_true() {
            let mut c = cand("button", "Menu");
            c.expanded = Some(true);
            assert_eq!(item_of_only(c).map(|i| i.states), Some(vec!["expanded"]));
        }

        #[test]
        fn a_selected_flag_that_is_false_is_not_listed() {
            let mut c = cand("tab", "Home");
            c.selected = Some(false);
            assert_eq!(item_of_only(c).map(|i| i.states), Some(Vec::new()));
        }

        #[test]
        fn the_region_prefers_sheet_then_alert_then_dialog_then_composer() {
            let mut all = cand("button", "Go");
            all.in_sheet = true;
            all.in_alert = true;
            all.in_dialog = true;
            all.in_composer = true;
            let mut no_sheet = all.clone();
            no_sheet.in_sheet = false;
            let mut no_alert = no_sheet.clone();
            no_alert.in_alert = false;
            let mut composer_only = no_alert.clone();
            composer_only.in_dialog = false;
            let regions: Vec<Option<&str>> = [all, no_sheet, no_alert, composer_only]
                .into_iter()
                .map(|c| item_of_only(c).and_then(|i| i.region))
                .collect();
            assert_eq!(
                regions,
                vec![
                    Some("sheet"),
                    Some("alert"),
                    Some("dialog"),
                    Some("composer")
                ]
            );
        }

        #[test]
        fn an_empty_href_path_has_no_href() {
            let mut c = cand("link", "Home");
            c.href_path = Some(String::new());
            assert_eq!(item_of_only(c).map(|i| i.href), Some(None));
        }

        #[test]
        fn an_href_keeps_only_the_redacted_path() {
            let mut c = cand("link", "Post");
            c.href_path = Some("/someone/status/1234567890?ref=abc".into());
            assert_eq!(
                item_of_only(c).and_then(|i| i.href),
                Some("/someone/status/[number]".into())
            );
        }

        #[test]
        fn an_external_host_hides_the_path() {
            let mut c = cand("link", "Out");
            c.href_path = Some("/secret".into());
            c.href_host = Some("example.com".into());
            assert_eq!(
                item_of_only(c).and_then(|i| i.href),
                Some("(external)".into())
            );
        }

        #[test]
        fn each_structural_role_is_dropped() {
            let roles = [
                "list",
                "listitem",
                "group",
                "row",
                "cell",
                "columnheader",
                "form",
                "img",
                "main",
                "banner",
            ];
            let kept: Vec<&str> = roles
                .into_iter()
                .filter(|role| item_of_only(cand(role, "named")).is_some())
                .collect();
            assert_eq!(kept, Vec::<&str>::new());
        }

        #[test]
        fn an_element_inside_an_article_is_dropped() {
            let mut c = cand("link", "body");
            c.in_article = true;
            assert_eq!(item_of_only(c), None);
        }
    }

    mod render_item {
        use super::*;

        #[test]
        fn an_unnamed_post() {
            let mut article = cand("article", "");
            article.author = None;
            assert_eq!(line_of(article), "[1] [post]\n");
        }

        #[test]
        fn a_named_post() {
            let mut article = cand("article", "");
            article.author = Some("@alice".into());
            assert_eq!(line_of(article), "[1] [post @alice]\n");
        }

        #[test]
        fn a_nameless_element_shows_only_its_role() {
            assert_eq!(line_of(cand("textbox", "")), "[1] textbox\n");
        }

        #[test]
        fn a_value_follows_the_name() {
            let mut c = cand("textbox", "Search");
            c.value = Some("rust".into());
            assert_eq!(line_of(c), "[1] textbox \"Search\" value=\"rust\"\n");
        }

        #[test]
        fn quotes_and_backslashes_in_a_name_are_escaped() {
            assert_eq!(
                line_of(cand("link", "say \"hi\" \\ bye")),
                "[1] link \"say \\\"hi\\\" \\\\ bye\"\n"
            );
        }

        #[test]
        fn quotes_in_a_value_are_escaped() {
            let mut c = cand("textbox", "Q");
            c.value = Some("a\"b".into());
            assert_eq!(line_of(c), "[1] textbox \"Q\" value=\"a\\\"b\"\n");
        }

        #[test]
        fn states_follow_the_value_in_braces() {
            let mut c = cand("switch", "Alerts");
            c.checked = Some(true);
            c.focused = true;
            assert_eq!(line_of(c), "[1] switch \"Alerts\" {checked focused}\n");
        }

        #[test]
        fn a_region_follows_the_states() {
            let mut c = cand("button", "Go");
            c.disabled = true;
            c.in_composer = true;
            assert_eq!(line_of(c), "[1] button \"Go\" {disabled} (composer)\n");
        }

        #[test]
        fn a_href_comes_last() {
            let mut c = cand("link", "Home");
            c.in_dialog = true;
            c.href_path = Some("/home".into());
            assert_eq!(line_of(c), "[1] link \"Home\" (dialog) -> /home\n");
        }

        #[test]
        fn every_part_in_order() {
            let mut c = cand("combobox", "Lang");
            c.value = Some("ja".into());
            c.expanded = Some(true);
            c.in_sheet = true;
            c.href_path = Some("/i/lang".into());
            assert_eq!(
                line_of(c),
                "[1] combobox \"Lang\" value=\"ja\" {expanded} (sheet) -> /i/lang\n"
            );
        }
    }

    mod build {
        use super::*;

        #[test]
        fn the_page_host_and_path_are_cleaned() {
            let mut v = view(Vec::new());
            v.page.host = "a@example.com".into();
            v.page.path = "/someone/status/1234567890?x=1#t".into();
            let snap = build(&v);
            assert_eq!(
                (snap.host, snap.path),
                (
                    "[email]".to_string(),
                    "/someone/status/[number]".to_string()
                )
            );
        }

        #[test]
        fn a_view_that_the_page_script_cut_stays_truncated() {
            let mut v = view(vec![cand("button", "Go")]);
            v.truncated = true;
            assert!(build(&v).truncated);
        }

        #[test]
        fn exactly_the_item_limit_is_not_truncated() {
            let many: Vec<Candidate> = (0..MAX_ITEMS)
                .map(|i| cand("button", &format!("b{i}")))
                .collect();
            assert!(!build(&view(many)).truncated);
        }

        #[test]
        fn dropped_candidates_do_not_consume_reference_numbers_but_keep_their_index() {
            let snap = build(&view(vec![cand("list", ""), cand("button", "Go")]));
            assert_eq!(
                snap.items
                    .iter()
                    .map(|i| (i.reference, i.candidate))
                    .collect::<Vec<_>>(),
                vec![(1, 1)]
            );
        }
    }
}
