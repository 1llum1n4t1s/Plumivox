//! 新しい画面の HTML に埋め込まれた GraphQL の結果の取り出し（純粋関数。通信もブラウザも使わない）。
//!
//! 新しい画面は、開いた一覧・投稿の最初の 1 ページを通信で取らず、HTML の `<script>` に JS の値で埋め込む。
//! 1 件の要求は「開始」（要求の番号・キー・操作名）と「完了」（同じ番号・キーと、応答の JSON の文字列）に分かれる。
//!
//! ```text
//! {kind:0,requestId:3,key:"<キー>",name:"UserOriginalsTimeline"}
//! {kind:1,requestId:3,key:"<キー>",result:$R[36]={kind:0,value:"<応答の JSON>"}}
//! ```
//!
//! 投稿の本文は JS の文字列の中にあり、引用符は必ず `\"` になるので、本文がこの形を装っても一致しない。
//! 取り出すのは許可した操作名の成功した結果だけで、アカウントの設定など他の値は読まない。

use std::sync::OnceLock;

use regex::Regex;

fn pattern(cell: &'static OnceLock<Regex>, source: &str) -> &'static Regex {
    cell.get_or_init(|| Regex::new(source).expect("fixed pattern"))
}

/// HTML に埋め込まれた、`allowed` の操作の結果を `(操作名, 応答の JSON の文字列)` で、書かれた順に返す。
/// 結果はあるのに文字列を復号できなければ `None`
pub fn results(html: &str, allowed: &[String]) -> Vec<(String, Option<String>)> {
    static SCRIPT: OnceLock<Regex> = OnceLock::new();
    static STARTED: OnceLock<Regex> = OnceLock::new();
    static COMPLETED: OnceLock<Regex> = OnceLock::new();
    let script = pattern(&SCRIPT, r"(?s)<script[^>]*>(.*?)</script>");
    let started = pattern(
        &STARTED,
        r#"\{kind:0,requestId:(\d+),key:"((?:[^"\\]|\\.)*)",name:"(\w+)"\}"#,
    );
    let completed = pattern(
        &COMPLETED,
        r#"\{kind:1,requestId:(\d+),key:"((?:[^"\\]|\\.)*)",result:\$R\[\d+\]=\{kind:0,value:"((?:[^"\\]|\\.)*)"\}\}"#,
    );
    let scripts: Vec<&str> = script
        .captures_iter(html)
        .filter_map(|c| c.get(1).map(|m| m.as_str()))
        .collect();
    let requests: Vec<[&str; 3]> = scripts
        .iter()
        .flat_map(|s| started.captures_iter(s).map(|c| c.extract().1))
        .filter(|[_, _, name]| allowed.iter().any(|a| a == name))
        .collect();
    scripts
        .iter()
        .flat_map(|s| completed.captures_iter(s).map(|c| c.extract().1))
        .filter_map(|[id, key, value]: [&str; 3]| {
            let [_, _, name] = requests.iter().find(|r| r[0] == id && r[1] == key)?;
            Some(((*name).to_string(), unescape(value)))
        })
        .collect()
}

/// JS の文字列リテラルの中身（引用符の内側）を復号する。知らない書き方・不正な文字は `None`
fn unescape(literal: &str) -> Option<String> {
    let mut out = String::with_capacity(literal.len());
    let mut rest = literal;
    // 前半だけ出たサロゲート（すぐ後の後半と組にする）
    let mut high: Option<u32> = None;
    while let Some(at) = rest.find('\\') {
        if at > 0 && high.is_some() {
            return None;
        }
        out.push_str(&rest[..at]);
        let mut chars = rest[at + 1..].chars();
        let kind = chars.next()?;
        rest = chars.as_str();
        let digits = match kind {
            'x' => 2,
            'u' => 4,
            _ => 0,
        };
        if digits == 0 {
            if high.is_some() {
                return None;
            }
            out.push(match kind {
                'n' => '\n',
                'r' => '\r',
                't' => '\t',
                'b' => '\u{8}',
                'f' => '\u{c}',
                'v' => '\u{b}',
                c if c.is_ascii_alphanumeric() => return None,
                c => c,
            });
            continue;
        }
        let hex = rest.get(..digits)?;
        if !hex.bytes().all(|b| b.is_ascii_hexdigit()) {
            return None;
        }
        let code = u32::from_str_radix(hex, 16).ok()?;
        rest = &rest[digits..];
        match (high.take(), code) {
            (None, 0xD800..=0xDBFF) => high = Some(code),
            (Some(h), 0xDC00..=0xDFFF) => {
                out.push(char::from_u32(
                    0x10000 + ((h - 0xD800) << 10) + (code - 0xDC00),
                )?);
            }
            (Some(_), _) => return None,
            (None, _) => out.push(char::from_u32(code)?),
        }
    }
    if high.is_some() {
        return None;
    }
    out.push_str(rest);
    Some(out)
}

#[cfg(test)]
mod tests {
    use super::*;

    mod results {
        const STARTED: &str = r#"{kind:0,requestId:3,key:"k\"1",name:"SearchByRawQuery"}"#;

        fn completed(id: u32, key: &str, value: &str) -> String {
            format!(
                r#"($R=>$R[34].next($R[35]={{kind:1,requestId:{id},key:"{key}",result:$R[36]={{kind:0,value:"{value}"}}}}))($R["tsr"])"#
            )
        }

        fn read(html: &str) -> Vec<(String, Option<String>)> {
            super::super::results(html, &["SearchByRawQuery".to_string()])
        }

        fn page(scripts: &[&str]) -> Vec<(String, Option<String>)> {
            let html: String = scripts
                .iter()
                .map(|s| format!("<p>text</p><script nonce=\"n\">{s}</script>"))
                .collect();
            read(&html)
        }

        #[test]
        fn a_result_in_a_later_script_is_paired_with_its_operation() {
            let done = completed(3, r#"k\"1"#, r#"{\"a\":\"\x3C\\n\"}"#);
            assert_eq!(
                page(&[&format!("x=[{STARTED}]"), &done]),
                [(
                    "SearchByRawQuery".to_string(),
                    Some(r#"{"a":"<\n"}"#.to_string())
                )]
            );
        }

        #[test]
        fn a_result_with_another_number_or_key() {
            let number = completed(4, r#"k\"1"#, "{}");
            let key = completed(3, "k2", "{}");
            assert_eq!(page(&[STARTED, &number, &key]), []);
        }

        #[test]
        fn an_operation_that_is_not_allowed() {
            let started = r#"{kind:0,requestId:3,key:"k",name:"viewerQuery"}"#;
            assert_eq!(page(&[started, &completed(3, "k", "{}")]), []);
        }

        #[test]
        fn a_result_that_cannot_be_decoded() {
            let done = completed(3, r#"k\"1"#, r"\q");
            assert_eq!(
                page(&[STARTED, &done]),
                [("SearchByRawQuery".to_string(), None)]
            );
        }

        #[test]
        fn a_failed_result() {
            let failed = r#"{kind:1,requestId:3,key:"k\"1",result:$R[36]={kind:1,error:"e"}}"#;
            assert_eq!(page(&[STARTED, failed]), []);
        }

        #[test]
        fn text_inside_a_result_that_imitates_a_result() {
            let imitation = completed(3, r#"k\"1"#, "{}")
                .replace('\\', r"\\")
                .replace('"', "\\\"");
            let found = page(&[STARTED, &completed(3, r#"k\"1"#, &imitation)]);
            assert_eq!(found.len(), 1);
            assert!(
                found[0].1.as_ref().is_some_and(|v| v.contains("kind:1")),
                "{found:?}"
            );
        }

        #[test]
        fn the_same_text_outside_a_script() {
            let html = format!("{STARTED}{}", completed(3, r#"k\"1"#, "{}"));
            assert_eq!(read(&html), []);
        }
    }

    mod unescape {
        use super::*;

        #[test]
        fn every_supported_escape() {
            assert_eq!(
                unescape(r#"あ\"\\\/\n\r\t\b\f\v\x3C\u2028\ud83d\ude00z"#).as_deref(),
                Some("あ\"\\/\n\r\t\u{8}\u{c}\u{b}<\u{2028}😀z")
            );
        }

        #[test]
        fn text_that_is_not_a_valid_literal() {
            for bad in [
                "\\",
                r"\q",
                r"\x4",
                r"\x+1",
                r"\u12",
                r"\u{41}",
                r"\ud83d",
                r"\ud83dx\ude00",
                r"\ud83d\n",
                r"\ud83d\u0041",
                r"\ude00",
                r"\xあ",
            ] {
                assert_eq!(unescape(bad), None, "{bad}");
            }
        }
    }
}
