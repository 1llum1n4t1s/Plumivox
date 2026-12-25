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
        absolute_dir(std::env::var_os("USERPROFILE"))
            .or_else(dirs::home_dir)
            .unwrap_or_default()
    } else {
        dirs::home_dir().unwrap_or_default()
    };
    let local_app_data = absolute_dir(std::env::var_os("LOCALAPPDATA"));
    default_secrets_path(&home, local_app_data, cfg!(target_os = "macos"))
}

/// 環境変数の場所。絶対パスのときだけ使う（空文字・相対パスは未設定と同じ。起動した場所で指す先が変わらないように）
pub(crate) fn absolute_dir(value: Option<std::ffi::OsString>) -> Option<PathBuf> {
    value.map(PathBuf::from).filter(|path| path.is_absolute())
}

/// 環境変数・引数の指定が無いときの既定の場所。旧 `dev/Secret/secrets.json` があればそれを優先する。
fn default_secrets_path(home: &Path, local_app_data: Option<PathBuf>, macos: bool) -> PathBuf {
    let legacy = home.join("dev").join("Secret").join("secrets.json");
    if legacy.exists() {
        return legacy;
    }
    if macos {
        home.join("Library/Application Support/Kagayoi/Plumivox/settings.json")
    } else {
        local_app_data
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

#[cfg(test)]
mod tests {
    use super::*;

    const KEEP: Fields = Fields {
        keep: ACCOUNT_FIELDS,
    };

    fn parse(text: &str) -> std::result::Result<Value, serde_json::Error> {
        parse_document(text.as_bytes(), KEEP)
    }

    fn picked(document: &Value, requested: Option<&str>) -> Result<XAccount> {
        select_x_account(document, requested.map(str::to_owned))
    }

    fn picked_code(document: &Value, requested: Option<&str>) -> String {
        picked(document, requested).unwrap_err().code.to_string()
    }

    fn resolved(section: Value, requested: Option<&str>) -> Result<String> {
        let configs = section.as_object().unwrap();
        AccountStore::resolve_name_in(
            configs.get("default_account"),
            configs,
            requested.map(str::to_owned),
        )
    }

    fn resolved_code(section: Value, requested: Option<&str>) -> String {
        resolved(section, requested).unwrap_err().code.to_string()
    }

    mod parse_document {
        use super::*;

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

        macro_rules! never_loaded {
            ($($name:ident: $secret:expr,)*) => {$(
                #[test]
                fn $name() {
                    let text = parse(SECRET_DOCUMENT).unwrap().to_string();
                    assert!(!text.contains($secret), "{text}");
                }
            )*};
        }

        never_loaded! {
            a_secret_value_is_not_loaded: "secret",
            an_api_key_field_is_not_loaded: "api_key",
            a_password_field_is_not_loaded: "password",
            a_totp_field_is_not_loaded: "totp",
            a_cookie_field_is_not_loaded: "cookie",
            a_proxy_field_is_not_loaded: "proxy",
            an_email_field_is_not_loaded: "email",
            the_old_plumivox_section_is_not_loaded: "plumivox",
        }

        #[test]
        fn the_default_account_of_the_legacy_section_is_kept() {
            let document = parse(SECRET_DOCUMENT).unwrap();
            assert_eq!(document["twitterapi_io"]["default_account"], "main");
        }

        #[test]
        fn a_legacy_account_keeps_only_the_user_name() {
            let document = parse(SECRET_DOCUMENT).unwrap();
            assert_eq!(
                document["twitterapi_io"]["main"],
                json!({"user_name":"legacy_user"})
            );
        }

        #[test]
        fn a_new_account_keeps_only_the_user_name() {
            let document = parse(SECRET_DOCUMENT).unwrap();
            assert_eq!(
                document["x_accounts"]["main"],
                json!({"user_name":"new_user"})
            );
        }

        #[test]
        fn a_legacy_only_document_still_selects_its_user() {
            let legacy_only = parse(
                r#"{"twitterapi_io":{"default_account":"main","main":{"user_name":"legacy_user","api_key":"k"}}}"#,
            )
            .unwrap();
            assert_eq!(picked(&legacy_only, None).unwrap().user_name, "legacy_user");
        }

        #[test]
        fn the_top_level_keeps_only_the_two_sections() {
            let document = parse(SECRET_DOCUMENT).unwrap();
            let mut keys: Vec<_> = document.as_object().unwrap().keys().cloned().collect();
            keys.sort();
            assert_eq!(keys, ["twitterapi_io", "x_accounts"]);
        }

        #[test]
        fn a_non_object_entry_is_dropped_from_the_section() {
            let document =
                parse(r#"{"x_accounts":{"a":{"user_name":"u"},"odd":"s","n":1,"l":[1],"z":null}}"#)
                    .unwrap();
            assert_eq!(document["x_accounts"], json!({"a":{"user_name":"u"}}));
        }

        #[test]
        fn the_default_account_is_kept_whatever_its_type() {
            let document = parse(r#"{"x_accounts":{"default_account":17}}"#).unwrap();
            assert_eq!(document["x_accounts"]["default_account"], 17);
        }

        #[test]
        fn nested_values_of_an_ignored_account_field_are_skipped() {
            let document = parse(
                r#"{"x_accounts":{"a":{"cookies":[{"deep":[1,2,{"x":null}]}],"user_name":"u"}}}"#,
            )
            .unwrap();
            assert_eq!(document["x_accounts"]["a"], json!({"user_name":"u"}));
        }

        #[test]
        fn a_section_that_is_an_array_becomes_an_empty_array() {
            let document = parse(r#"{"x_accounts":[1,{"a":2}]}"#).unwrap();
            assert_eq!(document["x_accounts"], json!([]));
        }

        #[test]
        fn a_section_that_is_a_boolean_keeps_its_value() {
            assert_eq!(parse(r#"{"x_accounts":true}"#).unwrap()["x_accounts"], true);
        }

        #[test]
        fn a_section_that_is_a_signed_integer_keeps_its_value() {
            assert_eq!(parse(r#"{"x_accounts":-3}"#).unwrap()["x_accounts"], -3);
        }

        #[test]
        fn a_section_that_is_an_unsigned_integer_keeps_its_value() {
            assert_eq!(parse(r#"{"x_accounts":3}"#).unwrap()["x_accounts"], 3);
        }

        #[test]
        fn a_section_that_is_a_float_keeps_its_value() {
            assert_eq!(parse(r#"{"x_accounts":1.5}"#).unwrap()["x_accounts"], 1.5);
        }

        #[test]
        fn a_section_that_is_a_string_becomes_an_empty_string() {
            assert_eq!(
                parse(r#"{"x_accounts":"secret"}"#).unwrap()["x_accounts"],
                ""
            );
        }

        #[test]
        fn a_section_that_is_null_stays_null() {
            assert_eq!(
                parse(r#"{"x_accounts":null}"#).unwrap()["x_accounts"],
                Value::Null
            );
        }

        #[test]
        fn an_empty_object_has_no_sections() {
            assert_eq!(parse("{}").unwrap(), json!({}));
        }

        #[test]
        fn a_top_level_array_is_refused() {
            assert!(parse("[]").is_err());
        }

        #[test]
        fn a_top_level_string_is_refused() {
            assert!(parse(r#""x""#).is_err());
        }

        #[test]
        fn text_after_the_document_is_refused() {
            assert!(parse("{} {}").is_err());
        }

        #[test]
        fn invalid_json_is_refused() {
            assert!(parse(r#"{"x_accounts":"#).is_err());
        }

        #[test]
        fn an_empty_input_is_refused() {
            assert!(parse("").is_err());
        }
    }

    mod resolve_name_in {
        use super::*;

        #[test]
        fn an_explicit_name_beats_the_default() {
            let section = json!({"default_account":"a","a":{},"b":{}});
            assert_eq!(resolved(section, Some("b")).unwrap(), "b");
        }

        #[test]
        fn an_explicit_name_beats_an_invalid_default() {
            let section = json!({"default_account":17,"first":{}});
            assert_eq!(resolved(section, Some("first")).unwrap(), "first");
        }

        #[test]
        fn the_default_is_used_without_an_explicit_name() {
            let section = json!({"default_account":"b","a":{},"b":{}});
            assert_eq!(resolved(section, None).unwrap(), "b");
        }

        #[test]
        fn a_numeric_default_is_invalid_even_with_one_account() {
            let section = json!({"default_account":17,"first":{}});
            assert_eq!(resolved_code(section, None), "ACCOUNT_DEFAULT_INVALID");
        }

        #[test]
        fn an_empty_default_is_invalid() {
            let section = json!({"default_account":"","a":{}});
            assert_eq!(resolved_code(section, None), "ACCOUNT_DEFAULT_INVALID");
        }

        #[test]
        fn a_blank_default_is_invalid() {
            let section = json!({"default_account":"  ","a":{}});
            assert_eq!(resolved_code(section, None), "ACCOUNT_DEFAULT_INVALID");
        }

        #[test]
        fn a_default_naming_a_missing_account_is_invalid() {
            let section = json!({"default_account":"gone","a":{}});
            assert_eq!(resolved_code(section, None), "ACCOUNT_DEFAULT_INVALID");
        }

        #[test]
        fn a_default_naming_a_non_object_is_invalid() {
            let section = json!({"default_account":"s","s":"text","a":{}});
            assert_eq!(resolved_code(section, None), "ACCOUNT_DEFAULT_INVALID");
        }

        #[test]
        fn a_default_naming_itself_is_invalid() {
            let section = json!({"default_account":"default_account","a":{}});
            assert_eq!(resolved_code(section, None), "ACCOUNT_DEFAULT_INVALID");
        }

        #[test]
        fn a_default_differing_only_in_case_is_invalid() {
            let section = json!({"default_account":"Main","main":{}});
            assert_eq!(resolved_code(section, None), "ACCOUNT_DEFAULT_INVALID");
        }

        #[test]
        fn the_only_account_is_chosen_without_a_default() {
            assert_eq!(resolved(json!({"only":{}}), None).unwrap(), "only");
        }

        #[test]
        fn non_object_entries_do_not_count_as_accounts() {
            let section = json!({"note":"text","n":1,"only":{},"l":[1]});
            assert_eq!(resolved(section, None).unwrap(), "only");
        }

        #[test]
        fn two_accounts_without_a_default_need_a_name() {
            assert_eq!(
                resolved_code(json!({"a":{},"b":{}}), None),
                "ACCOUNT_REQUIRED"
            );
        }

        #[test]
        fn no_accounts_need_a_name() {
            assert_eq!(resolved_code(json!({}), None), "ACCOUNT_REQUIRED");
        }

        #[test]
        fn a_default_without_any_account_is_invalid() {
            assert_eq!(
                resolved_code(json!({"default_account":"a"}), None),
                "ACCOUNT_DEFAULT_INVALID"
            );
        }

        #[test]
        fn an_empty_explicit_name_is_required_again() {
            assert_eq!(resolved_code(json!({"a":{}}), Some("")), "ACCOUNT_REQUIRED");
        }

        #[test]
        fn an_unknown_explicit_name_is_refused() {
            assert_eq!(
                resolved_code(json!({"a":{}}), Some("nope")),
                "ACCOUNT_UNKNOWN"
            );
        }

        #[test]
        fn an_explicit_default_account_key_is_refused() {
            let section = json!({"default_account":"a","a":{}});
            assert_eq!(
                resolved_code(section, Some("default_account")),
                "ACCOUNT_UNKNOWN"
            );
        }

        #[test]
        fn an_explicit_non_object_entry_is_refused() {
            let section = json!({"s":"text","a":{}});
            assert_eq!(resolved_code(section, Some("s")), "ACCOUNT_UNKNOWN");
        }

        #[test]
        fn an_explicit_name_differing_only_in_case_is_refused() {
            assert_eq!(
                resolved_code(json!({"main":{}}), Some("Main")),
                "ACCOUNT_UNKNOWN"
            );
        }
    }

    mod select_x_account {
        use super::*;

        fn two_accounts() -> Value {
            json!({"x_accounts":{
                "default_account":"blog",
                "release":{"user_name":"Rel_User"},
                "blog":{"user_name":"blog_user"}}})
        }

        #[test]
        fn an_explicit_name_selects_its_account() {
            let account = picked(&two_accounts(), Some("release")).unwrap();
            assert_eq!(
                account,
                XAccount {
                    account: "release".into(),
                    user_name: "Rel_User".into()
                }
            );
        }

        #[test]
        fn the_section_default_is_used_without_a_name() {
            let account = picked(&two_accounts(), None).unwrap();
            assert_eq!(
                account,
                XAccount {
                    account: "blog".into(),
                    user_name: "blog_user".into()
                }
            );
        }

        #[test]
        fn an_unknown_name_does_not_fall_back_to_the_default() {
            assert_eq!(
                picked_code(&two_accounts(), Some("nope")),
                "ACCOUNT_UNKNOWN"
            );
        }

        #[test]
        fn a_setting_name_cannot_be_the_default_key() {
            assert_eq!(
                picked_code(&two_accounts(), Some("default_account")),
                "ACCOUNT_UNKNOWN"
            );
        }

        #[test]
        fn an_invalid_default_is_refused_without_a_name() {
            let document = json!({"x_accounts":{"default_account":"gone","a":{"user_name":"a1"}}});
            assert_eq!(picked_code(&document, None), "ACCOUNT_DEFAULT_INVALID");
        }

        #[test]
        fn an_invalid_default_is_ignored_when_a_name_is_given() {
            let document = json!({"x_accounts":{"default_account":"gone","a":{"user_name":"a1"}}});
            assert_eq!(picked(&document, Some("a")).unwrap().account, "a");
        }

        #[test]
        fn a_single_account_is_chosen_without_a_default() {
            let document = json!({"x_accounts":{"only":{"user_name":"solo"}}});
            assert_eq!(picked(&document, None).unwrap().account, "only");
        }

        #[test]
        fn two_accounts_without_a_default_need_a_name() {
            let document = json!({"x_accounts":{"a":{"user_name":"aa"},"b":{"user_name":"bb"}}});
            assert_eq!(picked_code(&document, None), "ACCOUNT_REQUIRED");
        }

        #[test]
        fn the_legacy_section_gives_only_the_user_name_and_default() {
            let legacy = json!({"twitterapi_io":{
                "default_account":"main",
                "main":{"user_name":"legacy_user","api_key":"secret","proxy":"http://h:1"}}});
            assert_eq!(
                picked(&legacy, None).unwrap(),
                XAccount {
                    account: "main".into(),
                    user_name: "legacy_user".into()
                }
            );
        }

        #[test]
        fn x_accounts_hides_the_legacy_section() {
            let both = json!({
                "twitterapi_io":{"main":{"user_name":"legacy_user"}},
                "x_accounts":{"main":{"user_name":"new_user"}}});
            assert_eq!(picked(&both, None).unwrap().user_name, "new_user");
        }

        #[test]
        fn a_broken_x_accounts_does_not_fall_back_to_the_legacy_section() {
            let broken =
                json!({"x_accounts":[],"twitterapi_io":{"main":{"user_name":"legacy_user"}}});
            assert_eq!(picked_code(&broken, None), "CONFIG_UNAVAILABLE");
        }

        #[test]
        fn a_document_without_a_section_is_unavailable() {
            assert_eq!(picked_code(&json!({}), None), "CONFIG_UNAVAILABLE");
        }

        #[test]
        fn two_accounts_with_the_same_user_name_are_refused() {
            let document =
                json!({"x_accounts":{"a":{"user_name":"Same"},"b":{"user_name":"same"}}});
            assert_eq!(picked_code(&document, Some("a")), "ACCOUNT_DUPLICATE");
        }

        #[test]
        fn a_leading_at_does_not_hide_a_duplicate_user_name() {
            let document =
                json!({"x_accounts":{"a":{"user_name":"@same"},"b":{"user_name":"same"}}});
            assert_eq!(picked_code(&document, Some("a")), "ACCOUNT_DUPLICATE");
        }

        #[test]
        fn names_that_differ_only_in_case_are_refused() {
            let document =
                json!({"x_accounts":{"Main":{"user_name":"aa"},"main":{"user_name":"bb"}}});
            assert_eq!(picked_code(&document, Some("main")), "ACCOUNT_DUPLICATE");
        }

        #[test]
        fn a_missing_user_name_is_invalid() {
            let document = json!({"x_accounts":{"main":{}}});
            assert_eq!(picked_code(&document, None), "ACCOUNT_INVALID");
        }

        #[test]
        fn a_user_name_that_is_not_a_string_is_invalid() {
            let document = json!({"x_accounts":{"main":{"user_name":12}}});
            assert_eq!(picked_code(&document, None), "ACCOUNT_INVALID");
        }

        macro_rules! invalid_user_name {
            ($($name:ident: $bad:expr,)*) => {$(
                #[test]
                fn $name() {
                    let document = json!({"x_accounts":{"main":{"user_name":$bad}}});
                    assert_eq!(picked_code(&document, None), "ACCOUNT_INVALID");
                }
            )*};
        }

        invalid_user_name! {
            an_empty_user_name_is_invalid: "",
            a_user_name_with_a_space_is_invalid: "has space",
            a_user_name_with_an_at_is_invalid: "@alice",
            a_user_name_of_sixteen_chars_is_invalid: "sixteen_chars_xx",
            a_non_ascii_user_name_is_invalid: "日本語",
            a_user_name_with_a_hyphen_is_invalid: "a-b",
            a_user_name_with_a_trailing_newline_is_invalid: "alice\n",
        }

        #[test]
        fn a_user_name_of_fifteen_chars_is_valid() {
            let document = json!({"x_accounts":{"main":{"user_name":"fifteen_chars_x"}}});
            assert_eq!(
                picked(&document, None).unwrap().user_name,
                "fifteen_chars_x"
            );
        }

        #[test]
        fn a_user_name_of_one_char_is_valid() {
            let document = json!({"x_accounts":{"main":{"user_name":"a"}}});
            assert_eq!(picked(&document, None).unwrap().user_name, "a");
        }
    }

    mod list_x_accounts_of {
        use super::*;

        fn document() -> Value {
            json!({"x_accounts":{
                "default_account":"b",
                "a":{"user_name":"alice"},
                "b":{"user_name":"bad name"},
                "c":"not an object"}})
        }

        #[test]
        fn lists_the_object_entries_and_marks_the_default() {
            assert_eq!(
                list_x_accounts_of(&document(), None),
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
        }

        #[test]
        fn an_explicit_request_moves_the_default_mark() {
            let list = list_x_accounts_of(&document(), Some("a".into()));
            assert_eq!(
                list.iter().map(|i| i.is_default).collect::<Vec<_>>(),
                [true, false]
            );
        }

        #[test]
        fn nothing_is_marked_when_the_default_cannot_be_decided() {
            let document = json!({"x_accounts":{"a":{"user_name":"aa"},"b":{"user_name":"bb"}}});
            assert_eq!(
                list_x_accounts_of(&document, None)
                    .iter()
                    .filter(|i| i.is_default)
                    .count(),
                0
            );
        }

        #[test]
        fn a_document_without_a_section_lists_nothing() {
            assert_eq!(list_x_accounts_of(&json!({}), None), vec![]);
        }
    }

    mod requested_name {
        use super::*;

        fn env_is_unset() -> bool {
            std::env::var_os("PLUMIVOX_DEFAULT_ACCOUNT").is_none()
        }

        #[test]
        fn an_explicit_name_wins() {
            let store = AccountStore::new(None, Some("main".into()), None);
            assert_eq!(
                store.requested_name(Some("given")).as_deref(),
                Some("given")
            );
        }

        #[test]
        fn a_blank_startup_default_counts_as_unset() {
            if !env_is_unset() {
                return;
            }
            let store = AccountStore::new(None, Some("  ".into()), None);
            assert_eq!(store.requested_name(None), None);
        }

        #[test]
        fn the_startup_default_is_used_when_nothing_else_is_given() {
            if !env_is_unset() {
                return;
            }
            let store = AccountStore::new(None, Some("main".into()), None);
            assert_eq!(store.requested_name(None).as_deref(), Some("main"));
        }
    }
}
