// 人が読む固定文言（CLI の使い方・ヘルプ、`--setup` ウィザードの質問・表示・エラー、Setup 版の案内、
// `--uninstall-setup` の表示）を、利用者の言語設定に合わせて出す。
//
// 判定順:
// 1. PLUMIVOX_LANGUAGE（明示の上書き。テストや、OS と別の言語で使いたい利用者向け）
// 2. POSIX の LC_ALL → LC_MESSAGES → LANG（C / POSIX は「未設定」とみなして次へ進む）
// 3. OS の表示言語（Windows は GetUserDefaultUILanguage、macOS は AppleLanguages の先頭）
// 4. どれも判定できない・未対応の言語なら英語
//
// 対応言語は ja・en・zh-CN・zh-TW・ko・es・fr・de・pt-BR の9つ（共通仕様 APP-DISTRIBUTION.md の8節）。
// 文言は言語ごとの JSON 辞書（`locales/<タグ>.json`）に持ち、コードは安定した識別子のキーで参照する。
// 辞書に無いキーは英語、英語にも無ければキーそのものを返し、落ちない。
//
// AI が読む文言（MCP ツールの名前・説明・入力スキーマ、MCP 応答のエラー文）は英語に統一し、ここを通さない。
// stdio MCP の経路は標準出力が MCP 通信専用で、macOS の判定は子プロセスを起動するため、
// MCP の処理から `tr` を呼ばないこと（判定は初回の `tr` 呼び出しまで遅らせてある）。
// 1プロセスで判定は1回だけ行い、結果を使い回す。手本は Remnifold の native/src/locale.rs。
use std::collections::HashMap;
use std::path::Path;
use std::sync::OnceLock;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Language {
    Japanese,
    English,
    ChineseSimplified,
    ChineseTraditional,
    Korean,
    Spanish,
    French,
    German,
    PortugueseBrazil,
}

impl Language {
    /// 対応する全言語。辞書ファイルの一覧・整合テストはこの並びを基準にする。
    pub const ALL: [Language; 9] = [
        Language::Japanese,
        Language::English,
        Language::ChineseSimplified,
        Language::ChineseTraditional,
        Language::Korean,
        Language::Spanish,
        Language::French,
        Language::German,
        Language::PortugueseBrazil,
    ];

    /// 辞書ファイル名にも使う言語タグ。
    pub fn tag(self) -> &'static str {
        match self {
            Language::Japanese => "ja",
            Language::English => "en",
            Language::ChineseSimplified => "zh-CN",
            Language::ChineseTraditional => "zh-TW",
            Language::Korean => "ko",
            Language::Spanish => "es",
            Language::French => "fr",
            Language::German => "de",
            Language::PortugueseBrazil => "pt-BR",
        }
    }

    /// 辞書の JSON 原文（コンパイル時に埋め込む。実行時にファイルを読まない）。
    pub fn dictionary_source(self) -> &'static str {
        match self {
            Language::Japanese => include_str!("locales/ja.json"),
            Language::English => include_str!("locales/en.json"),
            Language::ChineseSimplified => include_str!("locales/zh-CN.json"),
            Language::ChineseTraditional => include_str!("locales/zh-TW.json"),
            Language::Korean => include_str!("locales/ko.json"),
            Language::Spanish => include_str!("locales/es.json"),
            Language::French => include_str!("locales/fr.json"),
            Language::German => include_str!("locales/de.json"),
            Language::PortugueseBrazil => include_str!("locales/pt-BR.json"),
        }
    }

    fn index(self) -> usize {
        Language::ALL
            .iter()
            .position(|language| *language == self)
            .expect("every language is listed")
    }
}

static CURRENT: OnceLock<Language> = OnceLock::new();

/// 現在の環境の言語。初回呼び出しで判定し、以後は同じ値を返す。
pub fn current() -> Language {
    *CURRENT.get_or_init(detect)
}

fn detect() -> Language {
    // 明示の上書きと POSIX のロケール変数は、空・C・POSIX 以外なら最初に見つかった値で決める。
    for name in ["PLUMIVOX_LANGUAGE", "LC_ALL", "LC_MESSAGES", "LANG"] {
        if let Some(language) = std::env::var(name).ok().as_deref().and_then(parse) {
            return language;
        }
    }
    os_language().unwrap_or(Language::English)
}

/// `ja`、`ja_JP.UTF-8`、`zh-Hant-TW`、`pt_BR`、`Japanese_Japan.932` などを対応言語に照合する。
/// 照合規則: `zh-Hans`・`zh-CN`・`zh-SG` は zh-CN、`zh-Hant`・`zh-TW`・`zh-HK`・`zh-MO` は zh-TW、
/// `pt`（`pt-PT` を含む）は pt-BR、それ以外は主言語で照合する。未対応の言語は英語。
/// 空文字・`C`・`POSIX`（`C.UTF-8` を含む）は判定材料にならないため None を返す。
pub fn parse(value: &str) -> Option<Language> {
    let value = value.trim();
    let base = value
        .split(['.', '@'])
        .next()
        .unwrap_or_default()
        .to_ascii_lowercase();
    if base.is_empty() || base == "c" || base == "posix" {
        return None;
    }
    let mut subtags = base.split(['_', '-']);
    let primary = subtags.next().unwrap_or_default();
    let rest: Vec<&str> = subtags.collect();
    Some(match primary {
        "ja" | "japanese" => Language::Japanese,
        "zh" => chinese(&rest),
        // Windows の英語名ロケール（`Chinese (Traditional)_Taiwan.950` など）。
        name if name.starts_with("chinese") => {
            if ["traditional", "taiwan", "hong kong", "macao", "macau"]
                .iter()
                .any(|marker| base.contains(marker))
            {
                Language::ChineseTraditional
            } else {
                Language::ChineseSimplified
            }
        }
        "ko" | "korean" => Language::Korean,
        "es" | "spanish" => Language::Spanish,
        "fr" | "french" => Language::French,
        "de" | "german" => Language::German,
        "pt" | "portuguese" => Language::PortugueseBrazil,
        _ => Language::English,
    })
}

/// `zh` の続きのタグから簡体字・繁体字を決める。文字体系（Hans/Hant）を地域より優先し、
/// どちらも無い `zh` だけの指定は簡体字とする。
fn chinese(rest: &[&str]) -> Language {
    if rest.contains(&"hant") {
        return Language::ChineseTraditional;
    }
    if rest.contains(&"hans") {
        return Language::ChineseSimplified;
    }
    if rest.iter().any(|tag| ["tw", "hk", "mo"].contains(tag)) {
        return Language::ChineseTraditional;
    }
    Language::ChineseSimplified
}

#[cfg(windows)]
fn os_language() -> Option<Language> {
    // SAFETY: 引数を取らず、利用者の表示言語の LANGID を返すだけの API。
    let id = unsafe { windows_sys::Win32::Globalization::GetUserDefaultUILanguage() };
    Some(language_from_langid(id))
}

/// Windows の LANGID を対応言語へ変換する。下位10bitが主言語、上位6bitが副言語で、
/// 中国語は副言語で簡体字・繁体字を分ける。未対応の言語は英語。
#[cfg_attr(not(windows), allow(dead_code))]
fn language_from_langid(id: u16) -> Language {
    match id & 0x3ff {
        0x11 => Language::Japanese,
        0x12 => Language::Korean,
        0x0a => Language::Spanish,
        0x0c => Language::French,
        0x07 => Language::German,
        // pt-PT（0x0816）も pt-BR として扱う。
        0x16 => Language::PortugueseBrazil,
        0x04 => {
            // 副言語: 0x01 台湾・0x03 香港・0x05 マカオ・0x1f（zh-Hant 0x7c04）は繁体字。
            match id >> 10 {
                0x01 | 0x03 | 0x05 | 0x1f => Language::ChineseTraditional,
                _ => Language::ChineseSimplified,
            }
        }
        _ => Language::English,
    }
}

#[cfg(target_os = "macos")]
fn os_language() -> Option<Language> {
    // GUI から起動された場合などは LANG が無いことがあるため、OS の言語順の先頭を読む。
    // 出力は `(\n    "ja-JP",\n    "en-JP"\n)` の形式。子の標準出力は取り込み、自分の標準出力へは流さない。
    let output = std::process::Command::new("/usr/bin/defaults")
        .args(["read", "-g", "AppleLanguages"])
        .stdin(std::process::Stdio::null())
        .stderr(std::process::Stdio::null())
        .output()
        .ok()
        .filter(|output| output.status.success())?;
    let text = String::from_utf8_lossy(&output.stdout);
    let first = text
        .split(['(', ')', ',', '\n'])
        .map(|part| part.trim().trim_matches('"'))
        .find(|part| !part.is_empty())?;
    parse(first)
}

#[cfg(not(any(windows, target_os = "macos")))]
fn os_language() -> Option<Language> {
    None
}

type Dictionary = HashMap<String, String>;

/// 言語ごとの辞書。初回参照時に JSON を読み、以後は使い回す（壊れた辞書は空として扱い、英語へ落とす）。
fn dictionary(language: Language) -> &'static Dictionary {
    static DICTIONARIES: [OnceLock<Dictionary>; 9] = [const { OnceLock::new() }; 9];
    DICTIONARIES[language.index()]
        .get_or_init(|| serde_json::from_str(language.dictionary_source()).unwrap_or_default())
}

/// 指定した言語でキーの文言を返す。辞書に無ければ英語、英語にも無ければキーそのもの。
pub fn tr_in(language: Language, key: &'static str) -> &'static str {
    dictionary(language)
        .get(key)
        .or_else(|| dictionary(Language::English).get(key))
        .map_or(key, String::as_str)
}

/// 現在の言語でキーの文言を返す。キーは整合テストが拾えるよう、必ず文字列リテラルで渡す。
pub fn tr(key: &'static str) -> &'static str {
    tr_in(current(), key)
}

/// `{name}` 形式のプレースホルダーを値に置き換える。
pub fn fill(template: &str, values: &[(&str, &str)]) -> String {
    let mut result = template.to_owned();
    for (name, value) in values {
        result = result.replace(&format!("{{{name}}}"), value);
    }
    result
}

/// 端末へ貼り付けて実行できる形のパス。導入先は PATH に無いので、コマンドの案内にはこの形を使う。
/// 安全な文字だけなら裸で、それ以外は Windows では PowerShell の `& '…'`、Unix では単一引用符で囲む。
/// 画面の案内専用（MCP の応答・ログには出さない）。
pub fn shell_path(path: &Path) -> String {
    let text = path.display().to_string();
    let separators = if cfg!(windows) { "\\/:._-" } else { "/:._-" };
    if text
        .chars()
        .all(|c| c.is_alphanumeric() || separators.contains(c))
    {
        return text;
    }
    if cfg!(windows) {
        // PowerShell は曲がった引用符（U+2018〜U+201B）も単一引用符として扱うので、同じく二重にする。
        let mut quoted = String::new();
        for c in text.chars() {
            quoted.push(c);
            if matches!(c, '\'' | '\u{2018}'..='\u{201B}') {
                quoted.push(c);
            }
        }
        format!("& '{quoted}'")
    } else {
        format!("'{}'", text.replace('\'', r"'\''"))
    }
}

/// 実行中の実行ファイルを呼ぶ、案内用の書き方（[`shell_path`]）。
pub fn current_command() -> String {
    std::env::current_exe().map_or_else(|_| "plumivox".to_owned(), |path| shell_path(&path))
}

/// 現在の言語でキーの文言を返し、プレースホルダーを置き換える。
pub fn tr_with(key: &'static str, values: &[(&str, &str)]) -> String {
    fill(tr(key), values)
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::collections::BTreeSet;
    use std::path::{Path, PathBuf};

    #[test]
    fn a_path_is_quoted_only_when_the_shell_needs_it() {
        #[cfg(windows)]
        let cases = [
            (
                r"C:\tools\plumivox-1.2\plumivox.exe",
                r"C:\tools\plumivox-1.2\plumivox.exe",
            ),
            (r"C:\my tools\p.exe", r"& 'C:\my tools\p.exe'"),
            (r"C:\it's\p.exe", r"& 'C:\it''s\p.exe'"),
            (r"C:\$x\p.exe", r"& 'C:\$x\p.exe'"),
        ];
        #[cfg(not(windows))]
        let cases = [
            ("/opt/plumivox-1.2/plumivox", "/opt/plumivox-1.2/plumivox"),
            ("/opt/my tools/p", "'/opt/my tools/p'"),
            ("/opt/it's/p", r"'/opt/it'\''s/p'"),
            ("/opt/$x/p", "'/opt/$x/p'"),
        ];
        for (path, expected) in cases {
            assert_eq!(shell_path(Path::new(path)), expected, "{path}");
        }
    }

    mod parse {
        use super::*;

        macro_rules! parses_as {
            ($($name:ident: $value:expr => $expected:expr,)*) => {$(
                #[test]
                fn $name() {
                    assert_eq!(parse($value), $expected);
                }
            )*};
        }

        parses_as! {
            a_bare_primary_tag: "ja" => Some(Language::Japanese),
            a_posix_name_with_a_codeset: "ja_JP.UTF-8" => Some(Language::Japanese),
            a_bcp47_tag: "ja-JP" => Some(Language::Japanese),
            mixed_case: "JA_jp" => Some(Language::Japanese),
            a_windows_english_name: "Japanese_Japan.932" => Some(Language::Japanese),
            a_modifier_after_at: "ja_JP@calendar=japanese" => Some(Language::Japanese),
            surrounding_whitespace_is_trimmed: "  ja_JP \n" => Some(Language::Japanese),
            english_with_a_codeset: "en_US.UTF-8" => Some(Language::English),
            bare_english: "en" => Some(Language::English),
            british_english: "en-GB" => Some(Language::English),
            an_unsupported_european_language: "it_IT" => Some(Language::English),
            an_unsupported_language_without_a_region: "ru" => Some(Language::English),
            an_unsupported_non_latin_name: "日本語" => Some(Language::English),
            an_empty_value: "" => None,
            only_whitespace: "  " => None,
            the_c_locale: "C" => None,
            the_c_locale_in_lower_case: "c" => None,
            the_c_locale_with_a_codeset: "C.UTF-8" => None,
            the_c_locale_with_a_modifier: "C@x" => None,
            the_posix_locale: "POSIX" => None,
            the_posix_locale_with_a_codeset: "posix.UTF-8" => None,
            only_a_codeset: ".UTF-8" => None,
            a_name_that_only_starts_with_c: "cs_CZ" => Some(Language::English),
        }

        parses_as! {
            zh_alone_is_simplified: "zh" => Some(Language::ChineseSimplified),
            zh_cn: "zh-CN" => Some(Language::ChineseSimplified),
            zh_cn_with_a_codeset: "zh_CN.UTF-8" => Some(Language::ChineseSimplified),
            zh_hans: "zh-Hans" => Some(Language::ChineseSimplified),
            zh_hans_cn: "zh-Hans-CN" => Some(Language::ChineseSimplified),
            zh_sg: "zh-SG" => Some(Language::ChineseSimplified),
            zh_hans_sg: "zh-Hans-SG" => Some(Language::ChineseSimplified),
            the_script_hans_beats_a_traditional_region: "zh-Hans-HK" => Some(Language::ChineseSimplified),
            a_region_without_a_script_is_simplified: "zh-JP" => Some(Language::ChineseSimplified),
            windows_chinese_china: "Chinese_China.936" => Some(Language::ChineseSimplified),
            windows_chinese_alone: "Chinese" => Some(Language::ChineseSimplified),
            zh_tw: "zh-TW" => Some(Language::ChineseTraditional),
            zh_tw_with_a_codeset: "zh_TW.UTF-8" => Some(Language::ChineseTraditional),
            zh_hant: "zh-Hant" => Some(Language::ChineseTraditional),
            zh_hant_with_underscores: "zh_Hant_TW" => Some(Language::ChineseTraditional),
            zh_hant_tw: "zh-Hant-TW" => Some(Language::ChineseTraditional),
            zh_hk: "zh-HK" => Some(Language::ChineseTraditional),
            zh_mo: "zh-MO" => Some(Language::ChineseTraditional),
            the_script_hant_beats_a_simplified_region: "zh-Hant-CN" => Some(Language::ChineseTraditional),
            windows_traditional_taiwan: "Chinese (Traditional)_Taiwan.950" => Some(Language::ChineseTraditional),
            windows_hong_kong: "Chinese_Hong Kong SAR.950" => Some(Language::ChineseTraditional),
            windows_macao: "Chinese_Macao SAR.950" => Some(Language::ChineseTraditional),
            windows_macau: "Chinese_Macau.950" => Some(Language::ChineseTraditional),
        }

        parses_as! {
            korean: "ko" => Some(Language::Korean),
            korean_with_a_codeset: "ko_KR.UTF-8" => Some(Language::Korean),
            windows_korean: "Korean_Korea.949" => Some(Language::Korean),
            spanish: "es" => Some(Language::Spanish),
            spanish_with_a_region: "es-MX" => Some(Language::Spanish),
            spanish_with_a_modifier: "es_ES@euro" => Some(Language::Spanish),
            windows_spanish: "Spanish_Spain.1252" => Some(Language::Spanish),
            french_with_a_modifier: "fr_FR@euro" => Some(Language::French),
            french_canadian: "fr-CA" => Some(Language::French),
            windows_french: "French_France.1252" => Some(Language::French),
            german: "de_DE" => Some(Language::German),
            austrian_german: "de-AT" => Some(Language::German),
            windows_german: "German_Germany.1252" => Some(Language::German),
            portuguese: "pt" => Some(Language::PortugueseBrazil),
            brazilian_portuguese: "pt-BR" => Some(Language::PortugueseBrazil),
            european_portuguese_is_brazilian: "pt_PT.UTF-8" => Some(Language::PortugueseBrazil),
            windows_portuguese: "Portuguese_Brazil.1252" => Some(Language::PortugueseBrazil),
        }
    }

    #[test]
    fn fill_replaces_every_occurrence_of_each_placeholder() {
        assert_eq!(
            fill("a {x} b {x} {y}", &[("x", "1"), ("y", "2")]),
            "a 1 b 1 2"
        );
    }

    fn dictionary_of(language: Language) -> serde_json::Map<String, serde_json::Value> {
        match serde_json::from_str(language.dictionary_source()).expect("dictionary is JSON") {
            serde_json::Value::Object(map) => map,
            _ => panic!("{} is not a JSON object", language.tag()),
        }
    }

    fn placeholders(text: &str) -> BTreeSet<String> {
        let mut found = BTreeSet::new();
        let mut rest = text;
        while let Some(start) = rest.find('{') {
            let Some(len) = rest[start..].find('}') else {
                break;
            };
            let name = &rest[start + 1..start + len];
            if !name.is_empty()
                && name
                    .bytes()
                    .all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || b == b'_')
            {
                found.insert(name.to_owned());
            }
            rest = &rest[start + len + 1..];
        }
        found
    }

    #[test]
    fn dictionaries_share_keys_and_placeholders() {
        let english = dictionary_of(Language::English);
        assert!(!english.is_empty());
        let english_keys: BTreeSet<_> = english.keys().cloned().collect();
        for language in Language::ALL {
            let dictionary = dictionary_of(language);
            let keys: BTreeSet<_> = dictionary.keys().cloned().collect();
            assert_eq!(keys, english_keys, "key set differs in {}", language.tag());
            for (key, value) in &dictionary {
                let text = value.as_str().unwrap_or_else(|| {
                    panic!("{}: {key} is not a string", language.tag());
                });
                assert!(
                    !text.trim().is_empty(),
                    "{}: {key} is empty",
                    language.tag()
                );
                assert_eq!(
                    placeholders(text),
                    placeholders(english[key].as_str().unwrap()),
                    "placeholders differ in {}: {key}",
                    language.tag()
                );
            }
        }
    }

    fn rust_sources(dir: &Path, found: &mut Vec<PathBuf>) {
        for entry in std::fs::read_dir(dir).unwrap() {
            let path = entry.unwrap().path();
            if path.is_dir() {
                rust_sources(&path, found);
            } else if path.extension().is_some_and(|ext| ext == "rs") {
                found.push(path);
            }
        }
    }

    /// コードが `tr("…")` / `tr_with("…", …)` で参照するキーを、ソースから集める（main.rs も含む）。
    fn referenced_keys() -> BTreeSet<String> {
        let root = Path::new(env!("CARGO_MANIFEST_DIR")).join("src");
        let mut files = Vec::new();
        rust_sources(&root, &mut files);
        let pattern = regex::Regex::new(r#"\btr(?:_with)?\(\s*"([A-Za-z0-9_.]+)""#).unwrap();
        let mut keys = BTreeSet::new();
        for file in files {
            // この辞書の実装・テスト自身（上のテキスト）は走査しない。
            if file.file_name().is_some_and(|name| name == "locale.rs") {
                continue;
            }
            let source = std::fs::read_to_string(&file).unwrap();
            for capture in pattern.captures_iter(&source) {
                keys.insert(capture[1].to_owned());
            }
        }
        keys
    }

    #[test]
    fn code_references_only_known_keys_and_every_key_is_used() {
        let english = dictionary_of(Language::English);
        let referenced = referenced_keys();
        assert!(!referenced.is_empty(), "no key references were found");
        for key in &referenced {
            assert!(english.contains_key(key), "unknown dictionary key: {key}");
        }
        for key in english.keys() {
            assert!(referenced.contains(key), "unused dictionary key: {key}");
        }
    }

    /// AI が読む文言（MCP ツールの定義）は英語に統一する。日本語などの非 ASCII 文字が混ざらないことを確かめる。
    #[test]
    fn mcp_tool_definitions_are_english() {
        let source = include_str!("tool-definitions.json");
        assert!(
            source.is_ascii(),
            "tool-definitions.json must stay English (ASCII only)"
        );
    }
}
