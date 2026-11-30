use crate::error::{AppError, Result};
use crate::storage;
use regex::Regex;
use serde::de::{self, DeserializeSeed, IgnoredAny, MapAccess, SeqAccess, Visitor};
use serde_json::{Map, Value, json};
use std::{
    fmt,
    path::{Path, PathBuf},
    sync::LazyLock,
};
use tokio::io::AsyncReadExt;

const MAX_BYTES: usize = 2 * 1024 * 1024;
// 以下の書式はセットアップ（setup.rs）が保存前に同じものを使う。MCPの読込み側と
// セットアップの書込み側で検証がずれないよう、定義はここだけに置く。
pub(crate) static USER_NAME: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"\A[A-Za-z0-9_]{1,15}\z").unwrap());

/// 起動時に正本を固定し、読込みに失敗しても別の設定へ切り替えない。
pub fn resolve_secrets_path(explicit: Option<PathBuf>) -> PathBuf {
    if let Some(path) = std::env::var_os("PLUMIVOX_SECRETS_FILE").filter(|s| !s.is_empty()) {
        return path.into();
    }
    if let Some(path) = explicit.filter(|p| !p.as_os_str().is_empty()) {
        return path;
    }
    // Nodeのos.homedir()と同じWindows環境変数の優先順位を維持する。
    // dirs::home_dir()単体はKnown Folderを返し、USERPROFILEを参照しない。
    let home = if cfg!(windows) {
        std::env::var_os("USERPROFILE")
            .filter(|s| !s.is_empty())
            .map(PathBuf::from)
            .or_else(dirs::home_dir)
            .unwrap_or_default()
    } else {
        dirs::home_dir().unwrap_or_default()
    };
    let legacy = home.join("dev").join("Secret").join("secrets.json");
    if legacy.exists() {
        return legacy;
    }
    if cfg!(target_os = "macos") {
        home.join("Library/Application Support/Kagayoi/Plumivox/settings.json")
    } else {
        std::env::var_os("LOCALAPPDATA")
            .filter(|s| !s.is_empty())
            .map(PathBuf::from)
            .unwrap_or_else(|| home.join("AppData/Local"))
            .join("Kagayoi/Plumivox/settings.json")
    }
}

// ---- 設定ファイルの読み込み（読む欄だけを取り出し、残りは読み飛ばす） ----

/// アカウントの設定から読む欄（ユーザー名だけ）。
const ACCOUNT_FIELDS: &[&str] = &["user_name"];

/// 読み込みで残す欄。
#[derive(Clone, Copy)]
struct Fields {
    /// アカウントの設定から残す欄。これ以外（API キー・パスワード・TOTP・Cookie・旧 proxy 欄など）は、
    /// 値を作らずに読み飛ばす（メモリに載せない。ファイルの書き換え・削除もしない）。
    keep: &'static [&'static str],
}

/// 設定ファイル全体。最上位は `x_accounts`・`twitterapi_io`（残す欄だけ）を読み、旧 `plumivox` 節などは読み飛ばす。
struct Document(Fields);

/// `x_accounts` / `twitterapi_io` の節。`default_account` と、設定名ごとの表（残す欄だけ）を読む。
struct Section(&'static [&'static str]);

/// 設定名ごとの表の1件。残す欄だけを読む。オブジェクトでなければ Null。
struct Entry(&'static [&'static str]);

fn drain_seq<'de, A: SeqAccess<'de>>(mut seq: A) -> std::result::Result<(), A::Error> {
    while seq.next_element::<IgnoredAny>()?.is_some() {}
    Ok(())
}

impl<'de> DeserializeSeed<'de> for Document {
    type Value = Value;
    fn deserialize<D: de::Deserializer<'de>>(self, d: D) -> std::result::Result<Value, D::Error> {
        d.deserialize_map(self)
    }
}

impl<'de> Visitor<'de> for Document {
    type Value = Value;
    fn expecting(&self, f: &mut fmt::Formatter) -> fmt::Result {
        f.write_str("a JSON object")
    }
    fn visit_map<A: MapAccess<'de>>(self, mut map: A) -> std::result::Result<Value, A::Error> {
        let mut out = Map::new();
        while let Some(key) = map.next_key::<String>()? {
            match key.as_str() {
                "x_accounts" | "twitterapi_io" => {
                    let section = map.next_value_seed(Section(self.0.keep))?;
                    out.insert(key, section);
                }
                _ => {
                    map.next_value::<IgnoredAny>()?;
                }
            }
        }
        Ok(Value::Object(out))
    }
}

impl<'de> DeserializeSeed<'de> for Section {
    type Value = Value;
    fn deserialize<D: de::Deserializer<'de>>(self, d: D) -> std::result::Result<Value, D::Error> {
        d.deserialize_any(self)
    }
}

impl<'de> Visitor<'de> for Section {
    type Value = Value;
    fn expecting(&self, f: &mut fmt::Formatter) -> fmt::Result {
        f.write_str("a settings section")
    }
    fn visit_map<A: MapAccess<'de>>(self, mut map: A) -> std::result::Result<Value, A::Error> {
        let mut out = Map::new();
        while let Some(key) = map.next_key::<String>()? {
            if key == "default_account" {
                let name: Value = map.next_value()?;
                out.insert(key, name);
            } else {
                // オブジェクトでない値は設定名として使われない（`is_profile`）ので、値も名前も残さない。
                let entry = map.next_value_seed(Entry(self.0))?;
                if entry.is_object() {
                    out.insert(key, entry);
                }
            }
        }
        Ok(Value::Object(out))
    }
    // 節がオブジェクトでないときは、型だけが分かる値（配列は空、他はそのまま）にする。
    fn visit_seq<A: SeqAccess<'de>>(self, seq: A) -> std::result::Result<Value, A::Error> {
        drain_seq(seq)?;
        Ok(Value::Array(Vec::new()))
    }
    fn visit_bool<E: de::Error>(self, v: bool) -> std::result::Result<Value, E> {
        Ok(Value::Bool(v))
    }
    fn visit_i64<E: de::Error>(self, v: i64) -> std::result::Result<Value, E> {
        Ok(Value::from(v))
    }
    fn visit_u64<E: de::Error>(self, v: u64) -> std::result::Result<Value, E> {
        Ok(Value::from(v))
    }
    fn visit_f64<E: de::Error>(self, v: f64) -> std::result::Result<Value, E> {
        Ok(Value::from(v))
    }
    fn visit_str<E: de::Error>(self, _: &str) -> std::result::Result<Value, E> {
        Ok(Value::String(String::new()))
    }
    fn visit_unit<E: de::Error>(self) -> std::result::Result<Value, E> {
        Ok(Value::Null)
    }
}

impl<'de> DeserializeSeed<'de> for Entry {
    type Value = Value;
    fn deserialize<D: de::Deserializer<'de>>(self, d: D) -> std::result::Result<Value, D::Error> {
        d.deserialize_any(self)
    }
}

impl<'de> Visitor<'de> for Entry {
    type Value = Value;
    fn expecting(&self, f: &mut fmt::Formatter) -> fmt::Result {
        f.write_str("an account setting")
    }
    fn visit_map<A: MapAccess<'de>>(self, mut map: A) -> std::result::Result<Value, A::Error> {
        let mut out = Map::new();
        while let Some(key) = map.next_key::<String>()? {
            if self.0.contains(&key.as_str()) {
                let value: Value = map.next_value()?;
                out.insert(key, value);
            } else {
                map.next_value::<IgnoredAny>()?;
            }
        }
        Ok(Value::Object(out))
    }
    fn visit_seq<A: SeqAccess<'de>>(self, seq: A) -> std::result::Result<Value, A::Error> {
        drain_seq(seq)?;
        Ok(Value::Null)
    }
    fn visit_bool<E: de::Error>(self, _: bool) -> std::result::Result<Value, E> {
        Ok(Value::Null)
    }
    fn visit_i64<E: de::Error>(self, _: i64) -> std::result::Result<Value, E> {
        Ok(Value::Null)
    }
    fn visit_u64<E: de::Error>(self, _: u64) -> std::result::Result<Value, E> {
        Ok(Value::Null)
    }
    fn visit_f64<E: de::Error>(self, _: f64) -> std::result::Result<Value, E> {
        Ok(Value::Null)
    }
    fn visit_str<E: de::Error>(self, _: &str) -> std::result::Result<Value, E> {
        Ok(Value::Null)
    }
    fn visit_unit<E: de::Error>(self) -> std::result::Result<Value, E> {
        Ok(Value::Null)
    }
}

/// 設定の JSON から、読む欄だけを持つ値を作る。オブジェクトでなければ Err。
fn parse_document(bytes: &[u8], fields: Fields) -> std::result::Result<Value, serde_json::Error> {
    let mut deserializer = serde_json::Deserializer::from_slice(bytes);
    let value = Document(fields).deserialize(&mut deserializer)?;
    deserializer.end()?;
    Ok(value)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn invalid_default_is_not_replaced_by_only_account() {
        // 明示名は不正な既定設定より優先する。
        let section = json!({"default_account":17,"first":{}});
        let configs = section.as_object().unwrap();
        let default = configs.get("default_account");
        assert_eq!(
            AccountStore::resolve_name_in(default, configs, Some("first".into())).unwrap(),
            "first"
        );
        assert_eq!(
            AccountStore::resolve_name_in(default, configs, None)
                .unwrap_err()
                .code,
            "ACCOUNT_DEFAULT_INVALID"
        );
    }

    fn picked(document: &Value, requested: Option<&str>) -> Result<XAccount> {
        select_x_account(document, requested.map(str::to_owned))
    }

    #[test]
    fn x_accounts_selection_keeps_the_account_selection_order() {
        let document = json!({"x_accounts":{
            "default_account":"blog",
            "release":{"user_name":"Rel_User"},
            "blog":{"user_name":"blog_user"}}});
        // 明示 > 節の default_account。
        assert_eq!(
            picked(&document, Some("release")).unwrap().user_name,
            "Rel_User"
        );
        let default = picked(&document, None).unwrap();
        assert_eq!(
            (default.account.as_str(), default.user_name.as_str()),
            ("blog", "blog_user")
        );
        // 無い設定名は、既定へ戻らず拒否する。
        assert_eq!(
            picked(&document, Some("nope")).unwrap_err().code,
            "ACCOUNT_UNKNOWN"
        );
        assert_eq!(
            picked(&document, Some("default_account")).unwrap_err().code,
            "ACCOUNT_UNKNOWN"
        );
        // 不正な既定は、明示の名前があるときだけ無視される。
        let bad_default = json!({"x_accounts":{"default_account":"gone","a":{"user_name":"a1"}}});
        assert_eq!(
            picked(&bad_default, None).unwrap_err().code,
            "ACCOUNT_DEFAULT_INVALID"
        );
        assert_eq!(picked(&bad_default, Some("a")).unwrap().account, "a");
        // 既定が無く、アカウントが1つだけなら、それを選ぶ。2つ以上なら指定が要る。
        let single = json!({"x_accounts":{"only":{"user_name":"solo"}}});
        assert_eq!(picked(&single, None).unwrap().account, "only");
        let pair = json!({"x_accounts":{"a":{"user_name":"aa"},"b":{"user_name":"bb"}}});
        assert_eq!(picked(&pair, None).unwrap_err().code, "ACCOUNT_REQUIRED");
    }

    #[test]
    fn legacy_section_is_read_only_when_x_accounts_is_absent() {
        // 旧節は user_name と default_account だけを読む（秘密値は XAccount に出ない）。
        let legacy = json!({"twitterapi_io":{
            "default_account":"main",
            "main":{"user_name":"legacy_user","api_key":"secret","proxy":"http://h:1"}}});
        let account = picked(&legacy, None).unwrap();
        assert_eq!(
            account,
            XAccount {
                account: "main".into(),
                user_name: "legacy_user".into()
            }
        );
        // x_accounts があれば旧節は見ない。
        let both = json!({
            "twitterapi_io":{"main":{"user_name":"legacy_user"}},
            "x_accounts":{"main":{"user_name":"new_user"}}});
        assert_eq!(picked(&both, None).unwrap().user_name, "new_user");
        // x_accounts が壊れているときに旧節へ戻らない。どちらも無ければ読めない。
        let broken = json!({"x_accounts":[],"twitterapi_io":{"main":{"user_name":"legacy_user"}}});
        assert_eq!(
            picked(&broken, None).unwrap_err().code,
            "CONFIG_UNAVAILABLE"
        );
        assert_eq!(
            picked(&json!({}), None).unwrap_err().code,
            "CONFIG_UNAVAILABLE"
        );
    }

    #[test]
    fn x_user_names_follow_the_x_naming_rule() {
        for bad in [
            "",
            "has space",
            "@alice",
            "sixteen_chars_xx",
            "日本語",
            "a-b",
        ] {
            let document = json!({"x_accounts":{"main":{"user_name":bad}}});
            assert_eq!(
                picked(&document, None).unwrap_err().code,
                "ACCOUNT_INVALID",
                "{bad:?}"
            );
        }
        let missing = json!({"x_accounts":{"main":{}}});
        assert_eq!(picked(&missing, None).unwrap_err().code, "ACCOUNT_INVALID");
        let fifteen = json!({"x_accounts":{"main":{"user_name":"fifteen_chars_x"}}});
        assert_eq!(picked(&fifteen, None).unwrap().user_name, "fifteen_chars_x");
    }

    #[test]
    fn x_account_list_marks_the_default_and_hides_invalid_names() {
        let document = json!({"x_accounts":{
            "default_account":"b",
            "a":{"user_name":"alice"},
            "b":{"user_name":"bad name"},
            "c":"not an object"}});
        let list = list_x_accounts_of(&document, None);
        assert_eq!(
            list,
            vec![
                XAccountInfo {
                    account: "a".into(),
                    user_name: Some("alice".into()),
                    is_default: false
                },
                XAccountInfo {
                    account: "b".into(),
                    user_name: None,
                    is_default: true
                },
            ]
        );
        assert!(list_x_accounts_of(&json!({}), None).is_empty());
    }

    #[test]
    fn blank_default_names_count_as_unset() {
        let store = AccountStore::new(None, Some("  ".into()), None);
        assert_eq!(
            store.requested_name(Some("given")).as_deref(),
            Some("given")
        );
        if std::env::var_os("PLUMIVOX_DEFAULT_ACCOUNT").is_none() {
            assert_eq!(store.requested_name(None), None);
        }
        let store = AccountStore::new(None, Some("main".into()), None);
        if std::env::var_os("PLUMIVOX_DEFAULT_ACCOUNT").is_none() {
            assert_eq!(store.requested_name(None).as_deref(), Some("main"));
        }
    }

    const SECRET_DOCUMENT: &str = r#"{
        "unrelated":{"api_key":"top-level-secret"},
        "twitterapi_io":{
            "default_account":"main",
            "api_key":"section-secret",
            "main":{"user_name":"legacy_user","api_key":"key-secret","password":"pw-secret",
                "email":"mail-secret@example.com","totp_secret":"totp-secret",
                "login_cookies":["cookie-secret",{"auth_token":"cookie-secret"}],
                "proxy":"http://u:proxy-secret@h:1","proxy_mode":"managed"},
            "odd":"scalar-secret"},
        "x_accounts":{"default_account":"main","main":{"user_name":"new_user","cookies":"cookie-secret"}},
        "plumivox":{"managed_proxy":{"ssh_host":"h"}}
    }"#;

    #[test]
    fn legacy_secrets_are_not_loaded_into_memory() {
        let fields = Fields {
            keep: ACCOUNT_FIELDS,
        };
        let document = parse_document(SECRET_DOCUMENT.as_bytes(), fields).unwrap();
        let text = document.to_string();
        for secret in [
            "secret", "api_key", "password", "totp", "cookie", "proxy", "email", "plumivox",
        ] {
            assert!(!text.contains(secret), "{secret} was loaded: {text}");
        }
        assert_eq!(document["twitterapi_io"]["default_account"], "main");
        assert_eq!(
            document["twitterapi_io"]["main"],
            json!({"user_name":"legacy_user"})
        );
        assert_eq!(
            document["x_accounts"]["main"],
            json!({"user_name":"new_user"})
        );
        // 旧節だけの設定でも、user_name と default_account は引き継がれる。
        let legacy_only = parse_document(
            br#"{"twitterapi_io":{"default_account":"main","main":{"user_name":"legacy_user","api_key":"k"}}}"#,
            fields,
        )
        .unwrap();
        assert_eq!(picked(&legacy_only, None).unwrap().user_name, "legacy_user");
        // オブジェクトでなければ読めない。
        assert!(parse_document(b"[]", fields).is_err());
        assert!(parse_document(br#"{"x_accounts":[1,2]}"#, fields).is_ok());
    }
}

fn error(code: &str, message: &str) -> AppError {
    AppError::new(code, message)
}
pub(crate) fn nonempty(value: &Value) -> bool {
    value.as_str().is_some_and(|s| !s.trim().is_empty())
}
fn matches(pattern: &LazyLock<Regex>, value: &Value) -> bool {
    value.as_str().is_some_and(|s| pattern.is_match(s))
}
fn valid_user(value: &Value) -> bool {
    matches(&USER_NAME, value)
}

fn config_unavailable() -> AppError {
    error(
        "CONFIG_UNAVAILABLE",
        "The account settings could not be read. Check the settings file.",
    )
}

/// ブラウザ方式のアカウント（選択済み）。
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct XAccount {
    /// 設定名。
    pub account: String,
    /// X のユーザー名（形式検証済み）。
    pub user_name: String,
}

/// ブラウザ方式のアカウント一覧の1件（`list_accounts` 用）。
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct XAccountInfo {
    pub account: String,
    /// 形式が正しいユーザー名。不正・未設定は `None`。
    pub user_name: Option<String>,
    pub is_default: bool,
}

/// ブラウザ方式が読むアカウントの節。最上位 `x_accounts` があればそれだけを読み、無いときだけ旧
/// `twitterapi_io` の節を読む（どちらも `default_account` とアカウント設定名ごとの表）。
/// `x_accounts` があるのにオブジェクトでなければ、旧節へ戻らず `None`（設定の異常）。
fn account_section(document: &Value) -> Option<&Map<String, Value>> {
    match document.get("x_accounts") {
        Some(section) => section.as_object(),
        None => document.get("twitterapi_io").and_then(Value::as_object),
    }
}

/// アカウント設定からユーザー名だけを取り出す（形式が正しいときだけ）。
fn x_user_name(config: &Value) -> Option<String> {
    valid_user(&config["user_name"]).then(|| config["user_name"].as_str().unwrap().to_owned())
}

/// ユーザー名の比較用の形（前後の空白と先頭の `@` を1個だけ外し、ASCII の大文字小文字を区別しない）。
/// `@@user` は `@user` のままで、不正なユーザー名として別の値になる。X のユーザー名は大文字小文字を区別しない。
/// setup.rs の重複判定もこの関数を使う。
pub(crate) fn user_key(user: &str) -> String {
    let user = user.trim();
    user.strip_prefix('@').unwrap_or(user).to_ascii_lowercase()
}

/// 設定の中の重複。どちらも取り違えの原因になるので、実行時のアカウント選択は拒否する。
/// 各組は2件以上の設定名（辞書順）で、値（ユーザー名）は持たない。
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Duplicates {
    /// 同じ X ユーザー名（比較は [`user_key`]）を持つ設定名の組。
    pub same_user: Vec<Vec<String>>,
    /// ASCII の大文字小文字だけが違う設定名の組。
    pub same_name: Vec<Vec<String>>,
}

impl Duplicates {
    pub fn is_empty(&self) -> bool {
        self.same_user.is_empty() && self.same_name.is_empty()
    }

    /// 応答用の値（設定名の組だけ。ユーザー名そのものは入れない）。
    pub fn to_value(&self) -> Value {
        json!({"sameUserName": self.same_user, "sameAccountName": self.same_name})
    }
}

/// 組の大きさが2件以上のものだけを、キーの順に取り出す。
fn groups_of(grouped: std::collections::BTreeMap<String, Vec<String>>) -> Vec<Vec<String>> {
    grouped
        .into_values()
        .filter(|names| names.len() > 1)
        .map(|mut names| {
            names.sort();
            names
        })
        .collect()
}

/// 節の中の重複を探す。ユーザー名は `user_name` が文字列で、比較用の形が空でないものだけを比べる。
fn find_duplicates(section: &Map<String, Value>) -> Duplicates {
    let mut by_user: std::collections::BTreeMap<String, Vec<String>> = Default::default();
    let mut by_name: std::collections::BTreeMap<String, Vec<String>> = Default::default();
    for (name, config) in section
        .iter()
        .filter(|(name, value)| AccountStore::is_profile(name, value))
    {
        by_name
            .entry(name.to_ascii_lowercase())
            .or_default()
            .push(name.clone());
        let key = config
            .get("user_name")
            .and_then(Value::as_str)
            .map(user_key)
            .filter(|key| !key.is_empty());
        if let Some(key) = key {
            by_user.entry(key).or_default().push(name.clone());
        }
    }
    Duplicates {
        same_user: groups_of(by_user),
        same_name: groups_of(by_name),
    }
}

fn account_duplicate(duplicates: &Duplicates) -> AppError {
    error(
        "ACCOUNT_DUPLICATE",
        "Two or more account settings share an X user name, or their names differ only in letter case, so an account could be mixed up. Nothing was run. Fix the settings so every account has its own user name and a distinct name.",
    )
    .with_details(json!({"duplicates": duplicates.to_value()}))
}

/// 設定名を選び、ユーザー名を検証して返す。`requested` は呼び出し側が決めた指定
/// （明示 → 環境変数 → 起動時の既定）で、無ければ節の `default_account`、唯一のアカウント、の順。
/// アカウントを指定していても、節に重複（同じユーザー名・大文字小文字だけが違う設定名）があれば拒否する。
fn select_x_account(document: &Value, requested: Option<String>) -> Result<XAccount> {
    let section = account_section(document).ok_or_else(config_unavailable)?;
    let duplicates = find_duplicates(section);
    if !duplicates.is_empty() {
        return Err(account_duplicate(&duplicates));
    }
    let account =
        AccountStore::resolve_name_in(section.get("default_account"), section, requested)?;
    let user_name = x_user_name(&section[&account]).ok_or_else(|| {
        error(
            "ACCOUNT_INVALID",
            "Set a valid X user name for the account setting.",
        )
    })?;
    Ok(XAccount { account, user_name })
}

/// アカウントの一覧。既定は選択の規則で決まるもの（決まらなければ該当なし）。
fn list_x_accounts_of(document: &Value, requested: Option<String>) -> Vec<XAccountInfo> {
    let Some(section) = account_section(document) else {
        return Vec::new();
    };
    let default =
        AccountStore::resolve_name_in(section.get("default_account"), section, requested).ok();
    section
        .iter()
        .filter(|(name, value)| AccountStore::is_profile(name, value))
        .map(|(name, config)| XAccountInfo {
            account: name.clone(),
            user_name: x_user_name(config),
            is_default: default.as_deref() == Some(name.as_str()),
        })
        .collect()
}

/// アカウント一覧と、設定の中の重複（`list_accounts` 用）。
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct XAccountList {
    pub accounts: Vec<XAccountInfo>,
    pub duplicates: Duplicates,
}

#[derive(Clone)]
pub struct AccountStore {
    source: PathBuf,
    profile: Option<String>,
    /// このサーバーが実際に使う状態ルート。冷却ガード・拒否記録・ブラウザのプロファイルも同じ場所を使う。
    state_root: Option<PathBuf>,
}

impl AccountStore {
    pub fn new(
        secrets_path: Option<PathBuf>,
        profile: Option<String>,
        state_directory: Option<PathBuf>,
    ) -> Self {
        Self {
            source: resolve_secrets_path(secrets_path),
            profile,
            state_root: storage::state_root(state_directory),
        }
    }

    /// 状態ルート（決められなければ `None`）。
    pub(crate) fn state_root(&self) -> Option<&Path> {
        self.state_root.as_deref()
    }

    /// 設定ファイルを上限つきで読み、読む欄だけを持つ JSON のオブジェクトとして返す（節の有無は見ない）。
    /// 旧設定の秘密（API キー・パスワード・TOTP・Cookie など）は、値を作らずに読み飛ばす。
    async fn read_document(&self, fields: Fields) -> Result<Value> {
        let unavailable = config_unavailable;
        // 読込み前にもサイズを確認し、異常な設定で巨大な領域を確保しない。
        let file = tokio::fs::File::open(&self.source)
            .await
            .map_err(|_| unavailable())?;
        let metadata = file.metadata().await.map_err(|_| unavailable())?;
        if metadata.len() > MAX_BYTES as u64 {
            return Err(unavailable());
        }
        let mut bytes = Vec::new();
        file.take(MAX_BYTES as u64 + 1)
            .read_to_end(&mut bytes)
            .await
            .map_err(|_| unavailable())?;
        if bytes.len() > MAX_BYTES {
            return Err(unavailable());
        }
        parse_document(&bytes, fields).map_err(|_| unavailable())
    }

    /// ブラウザ方式用の読み込み。`x_accounts` か旧 `twitterapi_io` のどちらかの節が要る。
    /// 読むのはユーザー名と `default_account` だけ。
    async fn x_document(&self) -> Result<Value> {
        let value = self
            .read_document(Fields {
                keep: ACCOUNT_FIELDS,
            })
            .await?;
        if account_section(&value).is_none() {
            return Err(config_unavailable());
        }
        #[cfg(feature = "test-fixture")]
        crate::test_support::config_read(&self.source, &value);
        Ok(value)
    }

    /// 明示の名前 → 環境変数 → 起動時の既定、の順の指定（無ければ設定ファイル側の既定へ進む）。
    /// 環境変数と起動時の既定は、空（空白だけを含む）なら未設定と同じに扱う。
    fn requested_name(&self, account: Option<&str>) -> Option<String> {
        let given = |value: String| (!value.trim().is_empty()).then_some(value);
        account
            .map(str::to_owned)
            .or_else(|| {
                std::env::var("PLUMIVOX_DEFAULT_ACCOUNT")
                    .ok()
                    .and_then(given)
            })
            .or_else(|| self.profile.clone().and_then(given))
    }

    /// ブラウザ方式のアカウント（設定名とユーザー名）を選ぶ。秘密値は読まない。
    pub async fn get_x_account(&self, name: Option<&str>) -> Result<XAccount> {
        let document = self.x_document().await?;
        select_x_account(&document, self.requested_name(name))
    }

    /// ブラウザ方式のアカウント一覧。ユーザー名が不正な設定は `user_name: None`。
    /// 重複は拒否せず `duplicates` で返す（一覧は設定を直すための確認にも使うため）。
    pub async fn list_x_accounts(&self) -> Result<XAccountList> {
        let document = self.x_document().await?;
        let duplicates = account_section(&document)
            .map(find_duplicates)
            .unwrap_or_default();
        Ok(XAccountList {
            accounts: list_x_accounts_of(&document, self.requested_name(None)),
            duplicates,
        })
    }

    fn is_profile(name: &str, value: &Value) -> bool {
        name != "default_account" && value.is_object()
    }

    /// アカウント選択の本体。`default_account` の値は、読む節（`twitterapi_io` か `x_accounts`）のもの。
    fn resolve_name_in(
        default_account: Option<&Value>,
        configs: &Map<String, Value>,
        mut selected: Option<String>,
    ) -> Result<String> {
        if selected.is_none()
            && let Some(default) = default_account
        {
            if !nonempty(default)
                || !configs
                    .get(default.as_str().unwrap_or(""))
                    .is_some_and(|v| Self::is_profile(default.as_str().unwrap_or(""), v))
            {
                return Err(error(
                    "ACCOUNT_DEFAULT_INVALID",
                    "The default account setting is invalid. Set default_account to a registered account setting name.",
                ));
            }
            selected = default.as_str().map(str::to_owned);
        }
        if selected.is_none() {
            let mut profiles = configs
                .iter()
                .filter(|(name, value)| Self::is_profile(name, value));
            if let Some((name, _)) = profiles.next()
                && profiles.next().is_none()
            {
                selected = Some(name.clone());
            }
        }
        let selected = selected.filter(|s| !s.is_empty()).ok_or_else(|| {
            error(
                "ACCOUNT_REQUIRED",
                "Specify an account, or set a default account with setup.",
            )
        })?;
        if !configs
            .get(&selected)
            .is_some_and(|v| Self::is_profile(&selected, v))
        {
            return Err(error(
                "ACCOUNT_UNKNOWN",
                "The specified account setting does not exist.",
            ));
        }
        Ok(selected)
    }
}
