//! 対話式セットアップ。X のアカウントの設定名・ユーザー名・既定のアカウントを `x_accounts` へ保存し、
//! アカウントごとのブラウザ用プロファイルのフォルダーを作って、最後に `--login` へ進める。
//! X の資格情報・確認コード・Cookie は聞かず、保存もしない（ログインは利用者が Chrome の画面で行う）。
use crate::error::{AppError, Result};
use crate::locale::{current_command, tr, tr_with};
use std::path::PathBuf;

/// セットアップの失敗。端末の利用者が読むので、文言は利用者の言語の辞書から引く（コードは英字のまま）。
/// 整合テストがキーを拾えるよう、キーは match の各腕に文字列リテラルで書く。
fn fail(code: &str) -> AppError {
    let message = match code {
        "SETTINGS_CHANGED" => tr("setup.error.settings_changed"),
        "SETTINGS_SAVE_UNCERTAIN" => tr("setup.error.settings_save_uncertain"),
        "SETTINGS_TEMP_RETAINED" => tr("setup.error.settings_temp_retained"),
        "SETUP_BUSY" => tr("setup.error.setup_busy"),
        "ACL_UNSAFE" => tr("setup.error.acl_unsafe"),
        "DEFAULT_ACCOUNT_INVALID" => tr("setup.error.default_account_invalid"),
        "PATH_INVALID" => tr("setup.error.path_invalid"),
        "INPUT_REQUIRED" => tr("setup.error.input_required"),
        "MODE_INVALID" => tr("setup.error.mode_invalid"),
        "BROWSER_PROFILE_MISSING" => tr("setup.check.profile_missing"),
        "BROWSER_UNAVAILABLE" => tr("setup.check.chrome_missing"),
        _ => tr("setup.error.generic"),
    };
    AppError::new(code, message)
}

/// `--setup --check` で設定の読込み（`config.rs`）から返ったエラーを、利用者の言語の文言に置き換える。
/// `config.rs` の文言は MCP 応答として AI が読むため英語のままにしてあり、端末に出すここでだけ訳す。
/// 辞書に対応の無いコードは元のエラー（英語）をそのまま返す。
#[cfg(any(windows, target_os = "macos"))]
fn localize_check_error(error: AppError) -> AppError {
    let message = match error.code.as_str() {
        "ACCOUNT_INVALID" => tr("setup.check.account_invalid"),
        "CONFIG_UNAVAILABLE" if error.message == crate::config::SETTINGS_MISSING => {
            return AppError {
                message: tr_with("cli.config_missing", &[("executable", &current_command())]),
                ..error
            };
        }
        "CONFIG_UNAVAILABLE" => tr("setup.check.config_unavailable"),
        "ACCOUNT_DEFAULT_INVALID" => tr("setup.check.account_default_invalid"),
        "ACCOUNT_REQUIRED" => tr("setup.check.account_required"),
        "ACCOUNT_DUPLICATE" => tr("setup.check.account_duplicate"),
        "ACCOUNT_UNKNOWN" => tr("setup.check.account_unknown"),
        _ => return error,
    };
    AppError {
        message: message.to_owned(),
        ..error
    }
}

/// アカウント設定名の書式（セットアップだけが使う）。
static NAME: std::sync::LazyLock<regex::Regex> =
    std::sync::LazyLock::new(|| regex::Regex::new(r"\A[A-Za-z0-9_-]{1,64}\z").unwrap());

/// アカウント設定名として使えるか。
fn valid_account_name(name: &str) -> bool {
    NAME.is_match(name) && !name.eq_ignore_ascii_case("default_account")
}

#[derive(Default)]
struct Options {
    check: bool,
    settings: Option<PathBuf>,
    /// `--account`（無ければ質問する。既定の答えは `main`）。
    account: Option<String>,
    default: Option<String>,
    set_default: Option<String>,
    /// `--login` は質問せずに最後に `--login` を行い、`--no-login` は行わずに案内だけを出す。無ければ質問する。
    login: Option<bool>,
}
impl Options {
    fn parse(args: &[String]) -> Result<Self> {
        let mut o = Self::default();
        let mut i = 0;
        while i < args.len() {
            let flag = args[i].as_str();
            match flag {
                "--setup" => {}
                "--check" => o.check = true,
                "--login" | "--no-login" => {
                    if o.login.is_some() {
                        return Err(fail("MODE_INVALID"));
                    }
                    o.login = Some(flag == "--login");
                }
                "--settings-path" | "--account" | "--default-account" | "--set-default-account" => {
                    i += 1;
                    let value = args
                        .get(i)
                        .filter(|v| !v.is_empty() && !v.starts_with("--"))
                        .ok_or_else(|| fail("MODE_INVALID"))?
                        .clone();
                    match flag {
                        "--settings-path" => o.settings = Some(value.into()),
                        "--account" => o.account = Some(value),
                        "--default-account" => o.default = Some(value),
                        _ => o.set_default = Some(value),
                    }
                }
                _ => return Err(fail("MODE_INVALID")),
            }
            i += 1;
        }
        if (o.set_default.is_some() && (o.check || o.default.is_some() || o.login.is_some()))
            || (o.check && (o.default.is_some() || o.login.is_some()))
        {
            return Err(fail("MODE_INVALID"));
        }
        if o.account.as_deref().is_some_and(|a| !valid_account_name(a)) {
            return Err(fail("ACCOUNT_INVALID"));
        }
        Ok(o)
    }
}

pub async fn run(args: &[String]) -> Result<()> {
    let options = Options::parse(args)?;
    #[cfg(any(windows, target_os = "macos"))]
    {
        native::run(options).await
    }
    #[cfg(not(any(windows, target_os = "macos")))]
    {
        let _ = options;
        Err(fail("SETUP_UNAVAILABLE"))
    }
}

#[cfg(windows)]
#[path = "setup_windows.rs"]
mod windows;

#[cfg(any(windows, target_os = "macos"))]
mod native {
    #[cfg(windows)]
    use super::windows::{lock, path_ok};
    use super::*;
    use crate::locale::tr_with;
    use serde_json::{Map, Value, json};
    #[cfg(target_os = "macos")]
    use std::fs;
    #[cfg(target_os = "macos")]
    use std::os::unix::fs::{MetadataExt, OpenOptionsExt};
    #[cfg(target_os = "macos")]
    use std::path::Component;
    #[cfg(target_os = "macos")]
    use std::{
        fs::{File, OpenOptions},
        io::Read,
    };
    use std::{
        io::{self, Write},
        path::Path,
    };

    #[cfg(target_os = "macos")]
    fn path_ok(path: &Path) -> Result<()> {
        if !path.is_absolute() || path.components().any(|c| matches!(c, Component::ParentDir)) {
            return Err(fail("PATH_INVALID"));
        }
        for ancestor in path.ancestors() {
            match fs::symlink_metadata(ancestor) {
                Ok(meta) if meta.file_type().is_symlink() => return Err(fail("PATH_INVALID")),
                Ok(_) => {}
                Err(e) if e.kind() == io::ErrorKind::NotFound => {}
                Err(_) => return Err(fail("PATH_INVALID")),
            }
        }
        let home = dirs::home_dir().ok_or_else(|| fail("PATH_INVALID"))?;
        // Codex・Claude Code などホストの設定フォルダー、リポジトリ、プラグインルートを拒否する。
        let mut blocked = crate::agent_dirs::agent_user_roots(&home);
        blocked.push(PathBuf::from(env!("CARGO_MANIFEST_DIR")));
        blocked.extend(crate::agent_dirs::executable_plugin_root());
        // Setup（Velopack）の導入先（.app）は更新・削除で入れ替わるため、保存先にしない。
        blocked.extend(crate::agent_dirs::velopack_install_roots());
        if blocked.iter().any(|root| path.starts_with(root)) {
            return Err(fail("PATH_INVALID"));
        }
        Ok(())
    }
    #[cfg(target_os = "macos")]
    fn private(path: &Path, directory: bool) -> Result<()> {
        path_ok(path)?;
        let meta = fs::symlink_metadata(path).map_err(|_| fail("ACL_UNSAFE"))?;
        if meta.uid() != unsafe { libc::geteuid() }
            || meta.mode() & 0o077 != 0
            || meta.is_dir() != directory
            || (!directory && !meta.is_file())
        {
            return Err(fail("ACL_UNSAFE"));
        }
        Ok(())
    }
    #[cfg(target_os = "macos")]
    fn directory(path: &Path) -> Result<()> {
        path_ok(path)?;
        if path.exists() {
            return private(path, true);
        }
        let parent = path.parent().ok_or_else(|| fail("PATH_INVALID"))?;
        if !parent.exists() {
            directory(parent)?;
        }
        // 新規作成分だけを制限し、既存の親フォルダーの権限は変更しない。
        std::os::unix::fs::DirBuilderExt::mode(&mut fs::DirBuilder::new(), 0o700)
            .create(path)
            .map_err(|_| fail("ACL_UNSAFE"))?;
        private(path, true)
    }
    fn snapshot(path: &Path) -> Result<Option<Vec<u8>>> {
        read_snapshot(path, true)
    }
    #[cfg(windows)]
    fn writable_snapshot(path: &Path) -> Result<Option<Vec<u8>>> {
        read_snapshot(path, false)
    }
    fn read_snapshot(path: &Path, private_required: bool) -> Result<Option<Vec<u8>>> {
        #[cfg(windows)]
        {
            super::windows::snapshot(path, private_required)
        }
        #[cfg(target_os = "macos")]
        {
            path_ok(path)?;
            match fs::symlink_metadata(path) {
                Err(e) if e.kind() == io::ErrorKind::NotFound => Ok(None),
                Err(_) => Err(fail("SETTINGS_INVALID")),
                Ok(meta) => {
                    if !meta.is_file() || meta.len() > 2097152 {
                        return Err(fail("SETTINGS_INVALID"));
                    }
                    let _ = private_required;
                    private(path, false)?;
                    let file = File::open(path).map_err(|_| fail("SETTINGS_INVALID"))?;
                    if !file
                        .metadata()
                        .map_err(|_| fail("SETTINGS_INVALID"))?
                        .is_file()
                    {
                        return Err(fail("SETTINGS_INVALID"));
                    }
                    let mut bytes = Vec::new();
                    file.take(2097153)
                        .read_to_end(&mut bytes)
                        .map_err(|_| fail("SETTINGS_INVALID"))?;
                    if bytes.len() > 2097152 {
                        return Err(fail("SETTINGS_INVALID"));
                    }
                    Ok(Some(bytes))
                }
            }
        }
    }
    #[cfg(target_os = "macos")]
    fn lock(path: &Path) -> Result<File> {
        let parent = path.parent().ok_or_else(|| fail("PATH_INVALID"))?;
        directory(parent)?;
        let name = path
            .file_name()
            .and_then(|n| n.to_str())
            .ok_or_else(|| fail("PATH_INVALID"))?;
        let lock_path = parent.join(format!(".{name}.plumivox-setup.lock"));
        path_ok(&lock_path)?;
        let exists = lock_path.exists();
        if exists {
            private(&lock_path, false)?;
        }
        let mut options = OpenOptions::new();
        options.read(true).write(true).create(true).truncate(false);
        #[cfg(target_os = "macos")]
        options.mode(0o600).custom_flags(libc::O_NOFOLLOW);
        let file = options.open(&lock_path).map_err(|_| fail("ACL_UNSAFE"))?;
        private(&lock_path, false)?;
        file.try_lock().map_err(|_| fail("SETUP_BUSY"))?;
        Ok(file)
    }
    #[cfg(target_os = "macos")]
    struct Staging(PathBuf);
    #[cfg(target_os = "macos")]
    impl Drop for Staging {
        fn drop(&mut self) {
            let _ = fs::remove_file(&self.0);
        }
    }
    fn save(path: &Path, original: &Option<Vec<u8>>, doc: &Value) -> Result<()> {
        let parent = path.parent().ok_or_else(|| fail("PATH_INVALID"))?;
        #[cfg(windows)]
        let _parents = super::windows::guard_parent(path, true)?;
        #[cfg(target_os = "macos")]
        private(parent, true)?;
        let staging_path = parent.join(format!(".plumivox-{:032x}.tmp", rand::random::<u128>()));
        #[cfg(target_os = "macos")]
        let _staging = Staging(staging_path.clone());
        #[cfg(target_os = "macos")]
        let mut options = OpenOptions::new();
        #[cfg(target_os = "macos")]
        options.write(true).create_new(true);
        #[cfg(target_os = "macos")]
        options.mode(0o600).custom_flags(libc::O_NOFOLLOW);
        #[cfg(target_os = "macos")]
        let mut file = options
            .open(&staging_path)
            .map_err(|_| fail("SETTINGS_INVALID"))?;
        #[cfg(windows)]
        let mut file = super::windows::staging(&staging_path)?;
        let result = (|| {
            let bytes = serde_json::to_vec_pretty(doc).map_err(|_| fail("SETTINGS_INVALID"))?;
            if bytes.len() > 2097152 {
                return Err(fail("SETTINGS_INVALID"));
            }
            file.write_all(&bytes)
                .and_then(|_| file.sync_all())
                .map_err(|_| fail("SETTINGS_INVALID"))?;
            #[cfg(target_os = "macos")]
            private(&staging_path, false)?;
            #[cfg(windows)]
            super::windows::verify_staging(&file)?;
            #[cfg(windows)]
            let current = writable_snapshot(path)?;
            #[cfg(target_os = "macos")]
            let current = snapshot(path)?;
            if current != *original {
                return Err(fail("SETTINGS_CHANGED"));
            }
            #[cfg(windows)]
            super::windows::publish(&mut file, path, original.is_some())?;
            #[cfg(target_os = "macos")]
            {
                drop(file);
                replace(&staging_path, path, original.is_some())?;
            }
            #[cfg(target_os = "macos")]
            File::open(parent)
                .and_then(|f| f.sync_all())
                .map_err(|_| fail("SETTINGS_INVALID"))?;
            Ok(())
        })();
        #[cfg(windows)]
        {
            file.finish(result)
        }
        #[cfg(target_os = "macos")]
        {
            result
        }
    }
    #[cfg(target_os = "macos")]
    fn replace(staging: &Path, destination: &Path, replace_existing: bool) -> Result<()> {
        if replace_existing {
            fs::rename(staging, destination).map_err(|_| fail("SETTINGS_INVALID"))
        } else {
            use std::{ffi::CString, os::unix::ffi::OsStrExt};
            let source =
                CString::new(staging.as_os_str().as_bytes()).map_err(|_| fail("PATH_INVALID"))?;
            let destination = CString::new(destination.as_os_str().as_bytes())
                .map_err(|_| fail("PATH_INVALID"))?;
            // 宛先の初回作成と一時名の除去を一度で行い、既存ファイルを置換しない。
            // RENAME_EXCL未対応のファイルシステムでは安全に失敗する。
            if unsafe { libc::renamex_np(source.as_ptr(), destination.as_ptr(), libc::RENAME_EXCL) }
                == 0
            {
                Ok(())
            } else {
                let error = io::Error::last_os_error();
                Err(fail(if error.kind() == io::ErrorKind::AlreadyExists {
                    "SETTINGS_CHANGED"
                } else {
                    "SETTINGS_INVALID"
                }))
            }
        }
    }
    fn ask(prompt: &str, default: &str) -> Result<String> {
        print!(
            "{prompt}{}: ",
            if default.is_empty() {
                String::new()
            } else {
                format!(" [{default}]")
            }
        );
        io::stdout().flush().map_err(|_| fail("INPUT_REQUIRED"))?;
        let mut value = String::new();
        if io::stdin()
            .read_line(&mut value)
            .map_err(|_| fail("INPUT_REQUIRED"))?
            == 0
        {
            return Err(fail("INPUT_REQUIRED"));
        }
        let value = value.trim();
        Ok(if value.is_empty() {
            default.into()
        } else {
            value.into()
        })
    }
    /// 実効のアカウント節。`x_accounts` があればそれだけを、無いときだけ旧 `twitterapi_io` の節を
    /// 読み取りに使う（設定の読込み側 `config.rs` と同じ規則）。旧節は書き換えない。
    fn section(doc: &Value) -> Option<&Map<String, Value>> {
        match doc.get("x_accounts") {
            Some(section) => section.as_object(),
            None => doc.get("twitterapi_io").and_then(Value::as_object),
        }
    }
    fn names(doc: &Value) -> Vec<String> {
        section(doc)
            .map(|m| {
                m.iter()
                    .filter(|(k, v)| k.as_str() != "default_account" && v.is_object())
                    .map(|(k, _)| k.clone())
                    .collect()
            })
            .unwrap_or_default()
    }
    /// 書き込む `x_accounts` の中身。既にあればそのまま、無ければ旧節の設定名・ユーザー名・既定のアカウントだけを
    /// 写した新しい表（API キーなどの秘密は写さない）。`x_accounts` ができると旧節は読まれなくなるため、
    /// 旧節のアカウントが選べなくならないよう、最初の書き込みで引き継ぐ。
    fn accounts_to_write(doc: &Value) -> Map<String, Value> {
        if let Some(existing) = doc.get("x_accounts").and_then(Value::as_object) {
            return existing.clone();
        }
        let mut accounts = Map::new();
        let Some(legacy) = doc.get("twitterapi_io").and_then(Value::as_object) else {
            return accounts;
        };
        for (name, value) in legacy {
            if name == "default_account" {
                if value.is_string() {
                    accounts.insert(name.clone(), value.clone());
                }
            } else if value.is_object() {
                let copied = match value.get("user_name").filter(|u| u.is_string()) {
                    Some(user) => json!({"user_name": user}),
                    None => json!({}),
                };
                accounts.insert(name.clone(), copied);
            }
        }
        accounts
    }

    /// 再ログインの案内に設定名（`--account`）を入れる失敗。キーは辞書の整合テストが拾えるよう文字列リテラルで書く。
    fn fail_for(code: &str, account: &str, settings: &Path) -> AppError {
        let executable = current_command();
        let values: &[(&str, &str)] = &[("account", account), ("executable", &executable)];
        let message = match code {
            "SETTINGS_EXISTS" => tr_with("setup.error.settings_exists", values),
            "PROFILE_UNAVAILABLE" => tr_with("setup.error.profile_unavailable", values),
            _ => tr_with("setup.error.login_incomplete", values),
        };
        AppError::new(code, with_settings_hint(message, settings))
    }

    /// `--login` と MCP サーバーは設定の場所を引数で受け取らないので、既定の選択順が `settings` を
    /// 選ばないときは、環境変数の指定を案内に足す。
    fn with_settings_hint(message: String, settings: &Path) -> String {
        if crate::config::resolve_secrets_path(None) == settings {
            return message;
        }
        let path = settings.display().to_string();
        format!(
            "{message}\n{}",
            tr_with("setup.login_settings_path", &[("path", &path)])
        )
    }

    /// 実効の節で、`user` と同じ X ユーザー名を持つアカウントの設定名（設定名の順）。
    fn accounts_with_user(doc: &Value, user: &str) -> Vec<String> {
        let key = crate::config::user_key(user);
        section(doc)
            .map(|m| {
                m.iter()
                    .filter(|(k, v)| k.as_str() != "default_account" && v.is_object())
                    .filter(|(_, v)| {
                        v.get("user_name")
                            .and_then(Value::as_str)
                            .is_some_and(|u| crate::config::user_key(u) == key)
                    })
                    .map(|(k, _)| k.clone())
                    .collect()
            })
            .unwrap_or_default()
    }

    /// 実効の節で、同じ X ユーザー名を複数のアカウントが持っているとき、そのユーザー名と設定名を返す。
    fn duplicate_user(doc: &Value) -> Option<(String, Vec<String>)> {
        let section = section(doc)?;
        section
            .values()
            .filter_map(|v| v.get("user_name").and_then(Value::as_str))
            .find_map(|user| {
                let names = accounts_with_user(doc, user);
                (names.len() > 1).then(|| (crate::config::user_key(user), names))
            })
    }

    /// `--check`。アカウントの選択とユーザー名、プロファイルのフォルダー、Chrome の場所を確かめる。
    /// ネットワークには出ず、Chrome も起動せず、何も作らない。
    async fn check(settings: PathBuf, account: Option<&str>) -> Result<()> {
        let store = crate::config::AccountStore::new(Some(settings), None, None);
        let selected = store
            .get_x_account(account)
            .await
            .map_err(localize_check_error)?;
        if !crate::browser::host::BrowserHost::new(None).profile_exists(&selected.user_name) {
            return Err(fail("BROWSER_PROFILE_MISSING"));
        }
        crate::browser::chrome::find_chrome().map_err(|_| fail("BROWSER_UNAVAILABLE"))?;
        Ok(())
    }

    /// 利用者の答えが「はい」か（`y`・`yes`、大文字小文字は問わない）。
    fn yes(answer: &str) -> bool {
        matches!(answer.trim().to_ascii_lowercase().as_str(), "y" | "yes")
    }

    pub async fn run(o: Options) -> Result<()> {
        let settings = crate::config::resolve_secrets_path(o.settings.clone());
        path_ok(&settings)?;
        let setup_lock = lock(&settings)?;
        #[cfg(windows)]
        let original = if o.check {
            snapshot(&settings)?
        } else {
            writable_snapshot(&settings)?
        };
        #[cfg(target_os = "macos")]
        let original = snapshot(&settings)?;
        // BOM は解析の直前にだけ外す（保存直前の一致の確認は生のバイト列で行う）。
        let mut doc: Value = match &original {
            Some(b) => serde_json::from_slice(crate::app_update::without_bom(b))
                .map_err(|_| fail("SETTINGS_INVALID"))?,
            None => json!({}),
        };
        if !doc.is_object() || doc.get("x_accounts").is_some_and(|v| !v.is_object()) {
            return Err(fail("SETTINGS_INVALID"));
        }
        let accounts = names(&doc);
        let existing_default = section(&doc)
            .and_then(|s| s.get("default_account"))
            .and_then(Value::as_str)
            .filter(|n| accounts.iter().any(|a| a == n))
            .map(str::to_owned);
        if section(&doc).is_some_and(|s| s.contains_key("default_account"))
            && existing_default.is_none()
            && o.set_default.is_none()
            && o.default.is_none()
        {
            return Err(fail("DEFAULT_ACCOUNT_INVALID"));
        }
        if o.check {
            if let Some((user, names)) = duplicate_user(&doc) {
                return Err(AppError::new(
                    "USER_DUPLICATE_IN_SETTINGS",
                    tr_with(
                        "setup.check.user_duplicate",
                        &[("user", &user), ("accounts", &names.join(", "))],
                    ),
                ));
            }
            check(settings, o.account.as_deref()).await?;
            println!("{}", tr("setup.check_ok"));
            return Ok(());
        }
        // 書き込む `x_accounts` の中にオブジェクトでない項目があると、同名の追加で黙って上書きしてしまう。
        if doc
            .get("x_accounts")
            .and_then(Value::as_object)
            .is_some_and(|s| {
                s.iter()
                    .any(|(k, v)| k.as_str() != "default_account" && !v.is_object())
            })
        {
            return Err(fail("SETTINGS_INVALID"));
        }
        if let Some(default) = o.set_default {
            if !accounts.contains(&default) {
                return Err(fail("DEFAULT_ACCOUNT_INVALID"));
            }
            let mut written = accounts_to_write(&doc);
            written.insert("default_account".into(), json!(default));
            doc["x_accounts"] = Value::Object(written);
            save(&settings, &original, &doc)?;
            println!("{}", tr("setup.saved"));
            return Ok(());
        }
        let account = match o.account {
            Some(account) => account,
            None => {
                // 既に main があるときは、答えを省いて同名で拒否されないよう、既定の答えにしない。
                let suggested = if accounts.iter().any(|a| a.eq_ignore_ascii_case("main")) {
                    ""
                } else {
                    "main"
                };
                let answer = ask(tr("setup.prompt.account_name"), suggested)?;
                if !valid_account_name(&answer) {
                    return Err(fail("ACCOUNT_INVALID"));
                }
                answer
            }
        };
        // 大小違いで一致したときも、案内には登録済みの設定名を使う（`--account` は大小を区別する）。
        if let Some(existing) = accounts.iter().find(|a| a.eq_ignore_ascii_case(&account)) {
            return Err(fail_for("SETTINGS_EXISTS", existing, &settings));
        }
        let mut all = accounts;
        all.push(account.clone());
        let default = match o.default.or(existing_default) {
            Some(d) => d,
            None if all.len() == 1 => account.clone(),
            None => {
                println!(
                    "{}",
                    tr_with("setup.account_names", &[("names", &all.join(", "))])
                );
                ask(tr("setup.prompt.default_account"), "")?
            }
        };
        if !all.contains(&default) {
            return Err(fail("DEFAULT_ACCOUNT_INVALID"));
        }
        let answer = ask(tr("setup.prompt.x_user"), "")?;
        // 先頭の `@` は1個だけ外す（`config::user_key` と同じ規則。保存する値は大文字小文字を保つ）。
        let typed = answer.trim();
        let user = typed.strip_prefix('@').unwrap_or(typed).to_owned();
        if !crate::config::USER_NAME.is_match(&user) {
            return Err(fail("USER_INVALID"));
        }
        let taken = accounts_with_user(&doc, &user);
        if !taken.is_empty() {
            return Err(AppError::new(
                "USER_DUPLICATE",
                tr_with(
                    "setup.error.user_duplicate",
                    &[("user", &user), ("accounts", &taken.join(", "))],
                ),
            ));
        }
        let mut written = accounts_to_write(&doc);
        written.insert(account.clone(), json!({"user_name": user}));
        written.insert("default_account".into(), json!(default));
        doc["x_accounts"] = Value::Object(written);
        save(&settings, &original, &doc)?;
        println!("{}", tr("setup.saved"));
        // ログインは時間がかかるため、設定の排他を先に手放す。
        drop(setup_lock);
        // アカウントごとのプロファイル用フォルダーを作る（`--login` と投稿・読み取りが使う場所と同じ）。
        crate::browser::host::BrowserHost::new(None)
            .profile_dir(&user)
            .map_err(|_| fail_for("PROFILE_UNAVAILABLE", &account, &settings))?;
        let login_now = match o.login {
            Some(choice) => choice,
            None => yes(&ask(tr("setup.prompt.login_now"), "y")?),
        };
        if !login_now {
            let message = tr_with(
                "setup.login_next",
                &[
                    ("account", &account),
                    ("user", &user),
                    ("executable", &current_command()),
                ],
            );
            println!("{}", with_settings_hint(message, &settings));
            return Ok(());
        }
        let result =
            crate::login_cli::run_account(Some(account.clone()), Some(settings.clone())).await;
        if result.code == 0 {
            return Ok(());
        }
        // 別のアカウントでログインしていたときは「ログイン済み」にせず、どのプロファイルに誰でログインしたかを伝える。
        // プロファイルは消さない（利用者が X の画面でログアウトするか、別のアカウントとして登録し直す）。
        match result.actual {
            Some(actual) => Err(AppError::new(
                "LOGIN_MISMATCH",
                with_settings_hint(
                    tr_with(
                        "setup.error.login_mismatch",
                        &[
                            ("account", &account),
                            ("expected", &user),
                            ("actual", &actual),
                            ("executable", &current_command()),
                        ],
                    ),
                    &settings,
                ),
            )),
            None => Err(fail_for("LOGIN_INCOMPLETE", &account, &settings)),
        }
    }

    #[cfg(test)]
    mod accounts_to_write {
        use super::*;

        fn written(doc: Value) -> Value {
            Value::Object(accounts_to_write(&doc))
        }

        #[test]
        fn a_document_without_any_account_section() {
            assert_eq!(written(json!({})), json!({}));
        }

        #[test]
        fn an_existing_x_accounts_section_is_kept_as_is() {
            let doc = json!({
                "x_accounts": {"default_account": "main", "main": {"user_name": "alice", "extra": 1}},
                "twitterapi_io": {"legacy": {"user_name": "bob"}}
            });
            assert_eq!(
                written(doc),
                json!({"default_account": "main", "main": {"user_name": "alice", "extra": 1}})
            );
        }

        #[test]
        fn an_empty_x_accounts_section_hides_the_legacy_section() {
            let doc = json!({"x_accounts": {}, "twitterapi_io": {"legacy": {"user_name": "bob"}}});
            assert_eq!(written(doc), json!({}));
        }

        #[test]
        fn a_non_object_x_accounts_section_falls_back_to_the_legacy_section() {
            let doc =
                json!({"x_accounts": "broken", "twitterapi_io": {"legacy": {"user_name": "bob"}}});
            assert_eq!(written(doc), json!({"legacy": {"user_name": "bob"}}));
        }

        #[test]
        fn a_non_object_legacy_section() {
            assert_eq!(written(json!({"twitterapi_io": "broken"})), json!({}));
        }

        #[test]
        fn a_legacy_account_keeps_only_its_user_name() {
            let doc =
                json!({"twitterapi_io": {"main": {"user_name": "alice", "api_key": "secret"}}});
            assert_eq!(written(doc), json!({"main": {"user_name": "alice"}}));
        }

        #[test]
        fn a_legacy_account_without_a_user_name() {
            let doc = json!({"twitterapi_io": {"main": {"api_key": "secret"}}});
            assert_eq!(written(doc), json!({"main": {}}));
        }

        #[test]
        fn a_legacy_account_with_a_non_string_user_name() {
            let doc = json!({"twitterapi_io": {"main": {"user_name": 5}}});
            assert_eq!(written(doc), json!({"main": {}}));
        }

        #[test]
        fn a_legacy_entry_that_is_not_an_object() {
            let doc = json!({"twitterapi_io": {"main": "alice"}});
            assert_eq!(written(doc), json!({}));
        }

        #[test]
        fn a_legacy_string_default_account_is_carried_over() {
            let doc = json!({"twitterapi_io": {"default_account": "main", "main": {}}});
            assert_eq!(written(doc), json!({"default_account": "main", "main": {}}));
        }

        #[test]
        fn a_legacy_non_string_default_account_is_dropped() {
            let doc = json!({"twitterapi_io": {"default_account": {"name": "main"}, "main": {}}});
            assert_eq!(written(doc), json!({"main": {}}));
        }
    }

    #[cfg(all(test, target_os = "macos"))]
    mod tests {
        use super::*;
        use std::os::unix::fs::PermissionsExt;

        struct Area(PathBuf);
        impl Area {
            fn new() -> Self {
                let root = std::env::temp_dir().canonicalize().unwrap().join(format!(
                    "plumivox-setup-test-{:032x}",
                    rand::random::<u128>()
                ));
                directory(&root).unwrap();
                Self(root)
            }
        }
        impl Drop for Area {
            fn drop(&mut self) {
                // このテストだけが作成した専用ディレクトリを回収する。
                if self
                    .0
                    .file_name()
                    .unwrap()
                    .to_string_lossy()
                    .starts_with("plumivox-setup-test-")
                {
                    let _ = fs::remove_dir_all(&self.0);
                }
            }
        }

        #[test]
        fn initial_publish_preserves_concurrent_destination_and_publishes_when_absent() {
            let area = Area::new();
            let staging = area.0.join("staging.json");
            let destination = area.0.join("settings.json");
            fs::write(&staging, b"new settings").unwrap();
            fs::write(&destination, b"concurrent settings").unwrap();
            assert_eq!(
                replace(&staging, &destination, false).unwrap_err().code,
                "SETTINGS_CHANGED"
            );
            assert_eq!(fs::read(&destination).unwrap(), b"concurrent settings");
            assert_eq!(fs::read(&staging).unwrap(), b"new settings");
            let absent = area.0.join("absent.json");
            replace(&staging, &absent, false).unwrap();
            assert_eq!(fs::read(absent).unwrap(), b"new settings");
            assert!(!staging.exists());
        }

        #[test]
        fn snapshot_accepts_exact_byte_limit_and_rejects_one_extra_byte() {
            let area = Area::new();
            let path = area.0.join("settings.json");
            save(&path, &None, &json!({})).unwrap();
            let bytes = vec![b' '; 2097152];
            fs::write(&path, &bytes).unwrap();
            assert_eq!(snapshot(&path).unwrap().unwrap().len(), bytes.len());
            let mut file = OpenOptions::new().append(true).open(&path).unwrap();
            file.write_all(b" ").unwrap();
            drop(file);
            assert_eq!(snapshot(&path).unwrap_err().code, "SETTINGS_INVALID");
        }

        #[test]
        fn settings_changed_during_input_are_preserved() {
            let area = Area::new();
            let path = area.0.join("settings.json");
            save(&path, &None, &json!({"original":true})).unwrap();
            let before = snapshot(&path).unwrap();
            let changed = b"{\"changed_by_other_process\":true}";
            fs::write(&path, changed).unwrap();
            assert_eq!(
                save(&path, &before, &json!({"replacement":true}))
                    .unwrap_err()
                    .code,
                "SETTINGS_CHANGED"
            );
            assert_eq!(fs::read(path).unwrap(), changed);
            assert_eq!(fs::read_dir(&area.0).unwrap().count(), 1);
        }

        #[test]
        fn setup_lock_excludes_second_writer() {
            let area = Area::new();
            let path = area.0.join("settings.json");
            let first = lock(&path).unwrap();
            assert_eq!(lock(&path).unwrap_err().code, "SETUP_BUSY");
            drop(first);
            assert!(lock(&path).is_ok());
        }

        #[test]
        fn setup_rejects_symbolic_links_and_shared_permissions() {
            let area = Area::new();
            let target = area.0.join("settings.json");
            save(&target, &None, &json!({})).unwrap();
            let link = area.0.join("linked.json");
            std::os::unix::fs::symlink(&target, &link).unwrap();
            assert_eq!(snapshot(&link).unwrap_err().code, "PATH_INVALID");
            fs::set_permissions(&target, fs::Permissions::from_mode(0o644)).unwrap();
            assert_eq!(snapshot(&target).unwrap_err().code, "ACL_UNSAFE");
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    mod options_parse {
        use super::*;

        fn parse(args: &[&str]) -> Result<Options> {
            Options::parse(&args.iter().map(|a| a.to_string()).collect::<Vec<_>>())
        }

        fn rejected_with(args: &[&str]) -> Option<String> {
            parse(args).err().map(|e| e.code)
        }

        #[test]
        fn no_arguments() {
            let o = parse(&[]).unwrap();
            assert_eq!(
                (
                    o.check,
                    o.settings,
                    o.account,
                    o.default,
                    o.set_default,
                    o.login
                ),
                (false, None, None, None, None, None)
            );
        }

        #[test]
        fn the_setup_flag_alone() {
            assert!(!parse(&["--setup"]).unwrap().check);
        }

        #[test]
        fn the_check_flag() {
            assert!(parse(&["--check"]).unwrap().check);
        }

        #[test]
        fn login_and_no_login_together() {
            assert_eq!(
                rejected_with(&["--login", "--no-login"]).as_deref(),
                Some("MODE_INVALID")
            );
        }

        #[test]
        fn the_login_flag_twice() {
            assert_eq!(
                rejected_with(&["--login", "--login"]).as_deref(),
                Some("MODE_INVALID")
            );
        }

        #[test]
        fn a_settings_path() {
            assert_eq!(
                parse(&["--settings-path", "C:/x/settings.json"])
                    .unwrap()
                    .settings,
                Some(PathBuf::from("C:/x/settings.json"))
            );
        }

        #[test]
        fn a_set_default_account() {
            assert_eq!(
                parse(&["--set-default-account", "main"])
                    .unwrap()
                    .set_default
                    .as_deref(),
                Some("main")
            );
        }

        #[test]
        fn an_account_with_no_login() {
            let o = parse(&["--account", "work", "--no-login"]).unwrap();
            assert_eq!((o.account.as_deref(), o.login), (Some("work"), Some(false)));
        }

        #[test]
        fn a_default_account_with_login() {
            let o = parse(&["--default-account", "main", "--login"]).unwrap();
            assert_eq!((o.default.as_deref(), o.login), (Some("main"), Some(true)));
        }

        #[test]
        fn a_value_flag_at_the_end() {
            assert_eq!(
                rejected_with(&["--account"]).as_deref(),
                Some("MODE_INVALID")
            );
        }

        #[test]
        fn an_empty_value() {
            assert_eq!(
                rejected_with(&["--account", ""]).as_deref(),
                Some("MODE_INVALID")
            );
        }

        #[test]
        fn a_value_that_looks_like_a_flag() {
            assert_eq!(
                rejected_with(&["--account", "--login"]).as_deref(),
                Some("MODE_INVALID")
            );
        }

        #[test]
        fn an_unknown_flag() {
            assert_eq!(
                rejected_with(&["--no-such-option"]).as_deref(),
                Some("MODE_INVALID")
            );
        }

        #[test]
        fn a_removed_secret_argument() {
            assert_eq!(
                rejected_with(&["--api-key", "secret"]).as_deref(),
                Some("MODE_INVALID")
            );
        }

        #[test]
        fn check_with_login() {
            assert_eq!(
                rejected_with(&["--check", "--login"]).as_deref(),
                Some("MODE_INVALID")
            );
        }

        #[test]
        fn check_with_a_default_account() {
            assert_eq!(
                rejected_with(&["--check", "--default-account", "main"]).as_deref(),
                Some("MODE_INVALID")
            );
        }

        #[test]
        fn set_default_with_check() {
            assert_eq!(
                rejected_with(&["--set-default-account", "main", "--check"]).as_deref(),
                Some("MODE_INVALID")
            );
        }

        #[test]
        fn set_default_with_a_default_account() {
            assert_eq!(
                rejected_with(&["--set-default-account", "main", "--default-account", "main"])
                    .as_deref(),
                Some("MODE_INVALID")
            );
        }

        #[test]
        fn set_default_with_no_login() {
            assert_eq!(
                rejected_with(&["--set-default-account", "main", "--no-login"]).as_deref(),
                Some("MODE_INVALID")
            );
        }

        #[test]
        fn the_reserved_account_name() {
            assert_eq!(
                rejected_with(&["--account", "default_account"]).as_deref(),
                Some("ACCOUNT_INVALID")
            );
        }

        #[test]
        fn the_reserved_account_name_in_another_case() {
            assert_eq!(
                rejected_with(&["--account", "Default_Account"]).as_deref(),
                Some("ACCOUNT_INVALID")
            );
        }

        #[test]
        fn an_account_name_with_a_space() {
            assert_eq!(
                rejected_with(&["--account", "my work"]).as_deref(),
                Some("ACCOUNT_INVALID")
            );
        }

        #[test]
        fn an_account_name_with_non_ascii_letters() {
            assert_eq!(
                rejected_with(&["--account", "仕事"]).as_deref(),
                Some("ACCOUNT_INVALID")
            );
        }

        #[test]
        fn an_account_name_of_the_longest_allowed_length() {
            let name = "a".repeat(64);
            assert_eq!(parse(&["--account", &name]).unwrap().account, Some(name));
        }

        #[test]
        fn an_account_name_one_character_too_long() {
            let name = "a".repeat(65);
            assert_eq!(
                rejected_with(&["--account", &name]).as_deref(),
                Some("ACCOUNT_INVALID")
            );
        }

        #[test]
        fn an_account_name_with_a_trailing_newline() {
            assert_eq!(
                rejected_with(&["--account", "work\n"]).as_deref(),
                Some("ACCOUNT_INVALID")
            );
        }
    }
}
