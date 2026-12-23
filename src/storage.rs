//! 状態ルートの解決と、本人限定の保存先を扱う共通の作法。
//!
//! 冷却ガード（`post_guard`）・拒否記録（`rejection_log`）・ブラウザのプロファイル置き場（`browser::host`）・
//! 更新状態（`app_update`）が使う。状態ルートの決定、フォルダーの検査（ホスト設定フォルダー・プラグイン・
//! Setup の導入先・リンクの拒否）、本人限定の権限（Windows は保護付き DACL、Unix は 0700）、上限付きの読み込み、
//! 新規ファイルの作成だけを持つ。X の資格情報・Cookie は扱わず、保存もしない。
//! 旧方式（twitterapi.io）のセッションファイルは読まず、消さず、書き換えない。

use crate::config::absolute_dir;
use crate::error::{AppError, Result};
use sha2::{Digest, Sha256};
use std::{
    fs::{self, File, OpenOptions},
    io::Read,
    path::{Component, Path, PathBuf},
};

/// 状態ファイル1つの読み込み上限
const MAX_BYTES: u64 = 2 * 1024 * 1024;

/// 状態の保存先が使えないときの失敗（コード `SESSION_STORAGE_UNAVAILABLE` は互換のため維持する）
pub(crate) fn storage() -> AppError {
    AppError::new(
        "SESSION_STORAGE_UNAVAILABLE",
        "Check the state storage location.",
    )
}

/// UTF-8 文字列の SHA-256 を小文字16進で返す。保存先ディレクトリ名や照合値に使う。
pub(crate) fn hash(value: &str) -> String {
    hex::encode(Sha256::digest(value.as_bytes()))
}

/// データフォルダー（状態ルートの既定の親。`PLUMIVOX_STATE_DIR` の上書きは見ない）を、
/// 同じ検査・本人限定の権限で用意して返す。Setup（Velopack）導入版の更新状態（`app-update\`）の置き場に使う。
/// インストールフックが `--setup` より先にこのフォルダーを作っても、本人限定の権限になるようにするため、
/// 新規作成・既存のどちらでも [`platform::private`] を適用する（Windows は保護付き DACL、Unix は 0700）。
/// 検査・作成・権限設定のどれかに失敗したら None（呼び出し元は状態を残さない側へ倒す）。
pub(crate) fn private_data_root() -> Option<PathBuf> {
    let root = default_root()?;
    validate_directory(&root).ok()?;
    fs::create_dir_all(&root).ok()?;
    validate_directory(&root).ok()?;
    platform::private(&normalized_canonical(&root).ok()?).ok()?;
    Some(root)
}

/// 状態ルートの決定順: `PLUMIVOX_STATE_DIR` → 内部起動設定の `state_directory` → OS標準。
/// 冷却ガード・拒否記録・ブラウザのプロファイルが同じ場所を指すよう、ここ1か所で決める。
pub(crate) fn state_root(state_directory: Option<PathBuf>) -> Option<PathBuf> {
    std::env::var_os("PLUMIVOX_STATE_DIR")
        .filter(|s| !s.is_empty())
        .map(PathBuf::from)
        .or(state_directory)
        .or_else(default_root)
}

/// [`platform::private`] の公開口。フォルダーを本人限定にする（Windows は保護付き DACL、Unix は 0700）。
pub(crate) fn private_directory(path: &Path) -> Result<()> {
    platform::private(path)
}

fn default_root() -> Option<PathBuf> {
    #[cfg(windows)]
    {
        windows_default_root(
            std::env::var_os("LOCALAPPDATA"),
            std::env::var_os("USERPROFILE"),
            dirs::home_dir(),
        )
    }
    #[cfg(target_os = "macos")]
    {
        absolute_dir(std::env::var_os("HOME"))
            .map(|p| p.join("Library/Application Support/Kagayoi/Plumivox"))
    }
    #[cfg(not(any(windows, target_os = "macos")))]
    {
        absolute_dir(std::env::var_os("XDG_STATE_HOME"))
            .or_else(|| absolute_dir(std::env::var_os("HOME")).map(|p| p.join(".local/state")))
            .map(|p| p.join("Kagayoi/Plumivox"))
    }
}

/// Windows の既定の状態ルート。`LOCALAPPDATA` が無いときは、設定ファイル（`config`）と同じ `~/AppData/Local`
#[cfg(any(windows, test))]
fn windows_default_root(
    local_app_data: Option<std::ffi::OsString>,
    user_profile: Option<std::ffi::OsString>,
    known_home: Option<PathBuf>,
) -> Option<PathBuf> {
    absolute_dir(local_app_data)
        .or_else(|| {
            absolute_dir(user_profile)
                .or(known_home)
                .map(|home| home.join("AppData/Local"))
        })
        .map(|p| p.join("Kagayoi").join("Plumivox"))
}

pub(crate) fn normalized_canonical(path: &Path) -> Result<PathBuf> {
    let resolved = fs::canonicalize(path).map_err(|_| storage())?;
    #[cfg(windows)]
    {
        let s = resolved.to_string_lossy();
        if let Some(p) = s.strip_prefix(r"\\?\UNC\") {
            return Ok(PathBuf::from(format!(r"\\{p}")));
        }
        if let Some(p) = s.strip_prefix(r"\\?\") {
            return Ok(PathBuf::from(p));
        }
    }
    Ok(resolved)
}

fn path_inside(path: &Path, root: &Path) -> bool {
    #[cfg(windows)]
    {
        PathBuf::from(path.to_string_lossy().to_lowercase())
            .starts_with(PathBuf::from(root.to_string_lossy().to_lowercase()))
    }
    #[cfg(not(windows))]
    {
        path.starts_with(root)
    }
}

// 配布した実行ファイルは <plugin>/dist の下にある。ビルドした機械のマニフェストの場所だけに頼らず、
// プラグインの中を状態の保存先として拒否する。
fn runtime_plugin_root() -> Option<PathBuf> {
    let executable = std::env::current_exe().ok()?;
    let dist = executable.parent()?;
    if !dist
        .file_name()?
        .to_string_lossy()
        .eq_ignore_ascii_case("dist")
    {
        return None;
    }
    let root = dist.parent()?;
    for marker in ["mcp.json", "plugin.json"] {
        let metadata = fs::symlink_metadata(root.join(marker)).ok()?;
        if !metadata.is_file() || is_link(&metadata) {
            return None;
        }
    }
    Some(root.to_owned())
}

// まだ作っていないフォルダーでも、存在する祖先を正規化する。Windows の短い名前・接頭辞の別名による
// すり抜けもここで塞ぐ。
fn canonical_with_missing_tail(path: &Path) -> Result<PathBuf> {
    let mut ancestor = path.to_owned();
    let mut tail = Vec::new();
    loop {
        match fs::symlink_metadata(&ancestor) {
            Ok(_) => {
                let mut canonical = normalized_canonical(&ancestor)?;
                for component in tail.iter().rev() {
                    canonical.push(component);
                }
                return Ok(canonical);
            }
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => {
                tail.push(ancestor.file_name().ok_or_else(storage)?.to_owned());
                ancestor = ancestor.parent().ok_or_else(storage)?.to_owned();
            }
            Err(_) => return Err(storage()),
        }
    }
}

pub(crate) fn validate_directory(path: &Path) -> Result<()> {
    if !path.is_absolute()
        || path.parent().is_none()
        || path
            .components()
            .any(|c| matches!(c, Component::ParentDir | Component::CurDir))
    {
        return Err(storage());
    }
    validate_ancestors(path)?;
    let canonical = canonical_with_missing_tail(path)?;
    if canonical.parent().is_none() {
        return Err(storage());
    }
    // Codex・Claude Code などホストの設定フォルダー（環境変数での移動先を含む）を拒否する。
    // 既定名の階層はホーム以外にあっても下の名前判定で拒否する。
    let mut blocked = vec![PathBuf::from(env!("CARGO_MANIFEST_DIR"))];
    blocked.extend(crate::agent_dirs::agent_user_roots(
        &dirs::home_dir().unwrap_or_default(),
    ));
    if let Some(plugin) = runtime_plugin_root() {
        blocked.push(plugin);
    }
    // Setup（Velopack）の導入先も、プラグインと同じく更新・アンインストールで入れ替わる・消える場所なので拒否する。
    blocked.extend(crate::agent_dirs::velopack_install_roots());
    if blocked.iter().any(|root| {
        path_inside(path, root)
            || canonical_with_missing_tail(root).is_ok_and(|root| path_inside(&canonical, &root))
    }) || [path, canonical.as_path()]
        .iter()
        .any(|candidate| crate::agent_dirs::has_agent_dir_component(candidate))
    {
        return Err(storage());
    }
    Ok(())
}

pub(crate) fn validate_ancestors(path: &Path) -> Result<()> {
    for ancestor in path.ancestors() {
        match fs::symlink_metadata(ancestor) {
            Ok(meta) if meta.is_dir() && !is_link(&meta) => (),
            Ok(meta) if is_link(&meta) => {
                // 安全なジャンクション・シンボリックリンクの祖先は許す。validate_directory が
                // 解決後の実体を禁止先のすべてと比べる。
                let resolved = normalized_canonical(ancestor)?;
                if !fs::metadata(&resolved).map_err(|_| storage())?.is_dir() {
                    return Err(storage());
                }
            }
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => (),
            _ => return Err(storage()),
        }
    }
    Ok(())
}

pub(crate) fn is_link(meta: &fs::Metadata) -> bool {
    #[cfg(windows)]
    {
        use std::os::windows::fs::MetadataExt;
        meta.file_attributes() & 0x400 != 0
    }
    #[cfg(not(windows))]
    {
        meta.file_type().is_symlink()
    }
}

fn validate_optional_file(path: &Path) -> Result<()> {
    match fs::symlink_metadata(path) {
        Ok(meta) if meta.is_file() && !is_link(&meta) && meta.len() <= MAX_BYTES => Ok(()),
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => Ok(()),
        _ => Err(storage()),
    }
}

pub(crate) fn read_options() -> OpenOptions {
    let mut options = OpenOptions::new();
    options.read(true);
    #[cfg(unix)]
    {
        use std::os::unix::fs::OpenOptionsExt;
        options.custom_flags(libc::O_NOFOLLOW | libc::O_CLOEXEC);
    }
    #[cfg(windows)]
    {
        use std::os::windows::fs::OpenOptionsExt;
        options.custom_flags(windows_sys::Win32::Storage::FileSystem::FILE_FLAG_OPEN_REPARSE_POINT);
    }
    options
}

/// 排他ロックの結果（失敗は `Err`）。
pub(crate) enum Lock {
    Held(File),
    /// 約500ms待っても取れなかった（他が保持している）。
    Busy,
}

/// ロックを取る試行の間隔と回数（合計約500ms）。
const LOCK_STEP: std::time::Duration = std::time::Duration::from_millis(20);
const LOCK_ATTEMPTS: u32 = 25;

/// 排他ロックファイルを開いて（無ければ本人限定で作って）ロックを取る。リンクは開かない。
/// 約500msまで待って取れなければ `Busy`、開けない・通常ファイルでない・検査失敗は `Err`。
pub(crate) fn lock_file(path: &Path) -> Result<Lock> {
    let mut options = read_options();
    options.write(true).create(true).truncate(false);
    #[cfg(unix)]
    {
        use std::os::unix::fs::OpenOptionsExt;
        options.mode(0o600);
    }
    let file = options.open(path).map_err(|_| storage())?;
    let meta = file.metadata().map_err(|_| storage())?;
    if !meta.is_file() || is_link(&meta) {
        return Err(storage());
    }
    for _ in 0..LOCK_ATTEMPTS {
        match file.try_lock() {
            Ok(()) => return Ok(Lock::Held(file)),
            Err(std::fs::TryLockError::WouldBlock) => std::thread::sleep(LOCK_STEP),
            Err(std::fs::TryLockError::Error(_)) => return Err(storage()),
        }
    }
    Ok(Lock::Busy)
}

/// 状態ルートの下の `name\` を検査して返す。`create` が偽でフォルダーが無ければ None。
/// `create` が真なら、無ければ作り、作成後・既存のどちらでも本人限定にする。
/// 状態ルート・フォルダーがリンク・検査失敗なら Err（書かない・消さない）。
pub(crate) fn checked_directory(root: &Path, name: &str, create: bool) -> Result<Option<PathBuf>> {
    validate_directory(root)?;
    let dir = root.join(name);
    validate_directory(&dir)?;
    match fs::symlink_metadata(&dir) {
        Ok(meta) if meta.is_dir() && !is_link(&meta) => {}
        Ok(_) => return Err(storage()),
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => {
            if !create {
                return Ok(None);
            }
            fs::create_dir_all(&dir).map_err(|_| storage())?;
            validate_directory(&dir)?;
        }
        Err(_) => return Err(storage()),
    }
    if create {
        private_directory(&normalized_canonical(&dir)?)?;
    }
    Ok(Some(dir))
}

/// 同じフォルダーの一時ファイル `<prefix><16桁16進>.tmp`（本人限定）へ書いてから `dir\name` を置き換える。
/// 置換先が通常ファイル以外なら書かない。`prefix` は [`remove_temporaries`] と同じものを使う。
pub(crate) fn replace_file(dir: &Path, name: &str, prefix: &str, bytes: &[u8]) -> Result<()> {
    use std::io::Write;
    let destination = dir.join(name);
    match fs::symlink_metadata(&destination) {
        Ok(meta) if meta.is_file() && !is_link(&meta) => {}
        Ok(_) => return Err(storage()),
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => {}
        Err(_) => return Err(storage()),
    }
    let temporary = dir.join(format!("{prefix}{:016x}.tmp", rand::random::<u64>()));
    let written = (|| -> Result<()> {
        let mut file = new_private_file(&temporary)?;
        file.write_all(bytes).map_err(|_| storage())?;
        file.sync_all().map_err(|_| storage())?;
        drop(file);
        fs::rename(&temporary, &destination).map_err(|_| storage())
    })();
    if written.is_err() {
        let _ = fs::remove_file(&temporary);
    }
    written
}

/// 書込みの途中で止まって残った一時ファイル（`<prefix>*.tmp`）のうち、リンクでない通常ファイルだけを消す。
/// 排他を取った状態で呼ぶ（書込み中のものを消さないため）。
pub(crate) fn remove_temporaries(dir: &Path, prefix: &str) {
    let Ok(entries) = fs::read_dir(dir) else {
        return;
    };
    for entry in entries.flatten() {
        let name = entry.file_name();
        let name = name.to_string_lossy();
        if !(name.starts_with(prefix) && name.ends_with(".tmp")) {
            continue;
        }
        let path = entry.path();
        if fs::symlink_metadata(&path).is_ok_and(|meta| meta.is_file() && !is_link(&meta)) {
            let _ = fs::remove_file(&path);
        }
    }
}

/// 現在時刻（UNIX秒）。時計が1970年より前の異常値でも 0 として扱う。
pub(crate) fn now_unix() -> u64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map_or(0, |elapsed| elapsed.as_secs())
}

/// 秒（UNIX 時刻）を RFC3339（秒精度・Z）にする。変換できなければ空文字。
pub(crate) fn date_text(seconds: u64) -> String {
    chrono::DateTime::from_timestamp(seconds as i64, 0)
        .map(|time| time.to_rfc3339_opts(chrono::SecondsFormat::Secs, true))
        .unwrap_or_default()
}

/// 上限（2MiB）付きで状態ファイルを読む。リンク・通常ファイルでないもの・上限超えは失敗にする。
pub(crate) fn bounded_read(path: &Path) -> Result<Vec<u8>> {
    validate_optional_file(path)?;
    let file = read_options().open(path).map_err(|_| storage())?;
    let meta = file.metadata().map_err(|_| storage())?;
    if !meta.is_file() || is_link(&meta) || meta.len() > MAX_BYTES {
        return Err(storage());
    }
    let mut bytes = Vec::new();
    file.take(MAX_BYTES + 1)
        .read_to_end(&mut bytes)
        .map_err(|_| storage())?;
    if bytes.len() > MAX_BYTES as usize {
        return Err(storage());
    }
    Ok(bytes)
}

/// 既存を上書きせず、本人限定（Unix は 0600）で新規ファイルを作る。
pub(crate) fn new_private_file(path: &Path) -> Result<File> {
    let mut options = OpenOptions::new();
    options.write(true).create_new(true);
    #[cfg(unix)]
    {
        use std::os::unix::fs::OpenOptionsExt;
        options
            .mode(0o600)
            .custom_flags(libc::O_NOFOLLOW | libc::O_CLOEXEC);
    }
    options.open(path).map_err(|_| storage())
}

#[cfg(windows)]
mod platform {
    use super::*;
    use std::{
        ffi::OsStr,
        os::windows::ffi::OsStrExt,
        ptr::{null, null_mut},
    };
    use windows_sys::Win32::Security::{Authorization::*, *};

    fn wide(value: impl AsRef<OsStr>) -> Vec<u16> {
        value.as_ref().encode_wide().chain(Some(0)).collect()
    }
    // Win32 の境界だけ拡張絶対パスにする。
    fn file_path(path: &Path) -> Result<Vec<u16>> {
        Ok(wide(fs::canonicalize(path).map_err(|_| storage())?))
    }
    // 利用者SIDの取得・文字列化と LocalFree の RAII は共通モジュールを使う。
    use crate::windows_identity::{CurrentUser, Local};
    fn check_owner(path: &Path, sid: PSID) -> Result<()> {
        unsafe {
            let mut owner = null_mut();
            let mut descriptor = null_mut();
            if GetNamedSecurityInfoW(
                file_path(path)?.as_ptr(),
                SE_FILE_OBJECT,
                OWNER_SECURITY_INFORMATION,
                &mut owner,
                null_mut(),
                null_mut(),
                null_mut(),
                &mut descriptor,
            ) != 0
            {
                return Err(storage());
            }
            let _descriptor = Local(descriptor);
            if owner.is_null() || EqualSid(owner, sid) == 0 {
                return Err(storage());
            }
            Ok(())
        }
    }
    pub fn private(path: &Path) -> Result<()> {
        validate_ancestors(path)?;
        // `user` はこの関数の終わりまで保持し、`sid` がバッファより長生きしないようにする。
        let user = CurrentUser::query().ok_or_else(storage)?;
        let sid = user.sid();
        check_owner(path, sid)?;
        unsafe {
            let sid_utf16 = user.sid_utf16().ok_or_else(storage)?;
            let sid_string = String::from_utf16(&sid_utf16).map_err(|_| storage())?;
            let sddl = wide(format!("D:P(A;OICI;FA;;;{sid_string})"));
            let mut descriptor = null_mut();
            if ConvertStringSecurityDescriptorToSecurityDescriptorW(
                sddl.as_ptr(),
                1,
                &mut descriptor,
                null_mut(),
            ) == 0
            {
                return Err(storage());
            }
            let _descriptor = Local(descriptor);
            let mut present = 0;
            let mut defaulted = 0;
            let mut dacl = null_mut();
            if GetSecurityDescriptorDacl(descriptor, &mut present, &mut dacl, &mut defaulted) == 0
                || present == 0
                || dacl.is_null()
            {
                return Err(storage());
            }
            if SetNamedSecurityInfoW(
                file_path(path)?.as_ptr(),
                SE_FILE_OBJECT,
                DACL_SECURITY_INFORMATION | PROTECTED_DACL_SECURITY_INFORMATION,
                null_mut(),
                null_mut(),
                dacl,
                null(),
            ) != 0
            {
                return Err(storage());
            }
            check_owner(path, sid)?;
            // 設定関数の成功を証拠にせず、適用後の保護付き DACL を読み直して確かめる。
            let mut actual = null_mut();
            let mut actual_dacl = null_mut();
            if GetNamedSecurityInfoW(
                file_path(path)?.as_ptr(),
                SE_FILE_OBJECT,
                DACL_SECURITY_INFORMATION,
                null_mut(),
                null_mut(),
                &mut actual_dacl,
                null_mut(),
                &mut actual,
            ) != 0
            {
                return Err(storage());
            }
            let _actual = Local(actual);
            let mut control = 0;
            let mut revision = 0;
            if GetSecurityDescriptorControl(actual, &mut control, &mut revision) == 0
                || control & SE_DACL_PROTECTED == 0
                || actual_dacl.is_null()
                || (*actual_dacl).AceCount != 1
            {
                return Err(storage());
            }
            let mut ace = null_mut();
            if GetAce(actual_dacl, 0, &mut ace) == 0 {
                return Err(storage());
            }
            let allowed = &*(ace.cast::<ACCESS_ALLOWED_ACE>());
            let allowed_sid = (&allowed.SidStart as *const u32).cast_mut().cast();
            if allowed.Header.AceType != 0
                || allowed.Mask & 0x1f01ff != 0x1f01ff
                || EqualSid(allowed_sid, sid) == 0
            {
                return Err(storage());
            }
        }
        Ok(())
    }
}

#[cfg(unix)]
mod platform {
    use super::*;
    use std::os::unix::fs::{MetadataExt, PermissionsExt};

    pub fn private(path: &Path) -> Result<()> {
        let meta = fs::symlink_metadata(path).map_err(|_| storage())?;
        if !meta.is_dir() || is_link(&meta) || meta.uid() != unsafe { libc::geteuid() } {
            return Err(storage());
        }
        fs::set_permissions(path, fs::Permissions::from_mode(0o700)).map_err(|_| storage())?;
        let after = fs::symlink_metadata(path).map_err(|_| storage())?;
        if after.uid() != meta.uid() || after.mode() & 0o777 != 0o700 || is_link(&after) {
            return Err(storage());
        }
        Ok(())
    }
}

/// 試験用: フォルダーのリンクを作る（Unix はシンボリックリンク、Windows は管理者権限の要らないジャンクション）。
/// 消すときは `fs::remove_dir`（リンクだけが消え、指す先は残る）か、親ごと `fs::remove_dir_all` を使う。
#[cfg(test)]
pub(crate) fn make_directory_link(link: &Path, target: &Path) {
    #[cfg(unix)]
    std::os::unix::fs::symlink(target, link).unwrap();
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        let status = std::process::Command::new("cmd")
            .arg("/C")
            .arg("mklink")
            .arg("/J")
            .arg(link)
            .arg(target)
            .creation_flags(0x0800_0000)
            .stdin(std::process::Stdio::null())
            .stdout(std::process::Stdio::null())
            .stderr(std::process::Stdio::null())
            .status()
            .unwrap();
        assert!(status.success(), "mklink /J failed");
    }
    assert!(is_link(&fs::symlink_metadata(link).unwrap()));
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::test_dir::TestDir;

    fn scratch(name: &str) -> TestDir {
        TestDir::new(&format!("storage-{name}"))
    }

    #[test]
    fn an_empty_local_app_data_falls_back_to_the_profile() {
        let empty = || Some(std::ffi::OsString::new());
        let home = base_home();
        let expected = home.join("AppData/Local").join("Kagayoi").join("Plumivox");
        assert_eq!(
            windows_default_root(empty(), Some(home.clone().into()), None),
            Some(expected.clone())
        );
        assert_eq!(
            windows_default_root(None, empty(), Some(home)),
            Some(expected)
        );
        assert_eq!(windows_default_root(empty(), empty(), None), None);
        // 相対パスは、起動した場所で指す先が変わるので使わない
        let relative = || Some(std::ffi::OsString::from("relative"));
        assert_eq!(
            windows_default_root(relative(), relative(), Some(base_home())),
            Some(base_home().join("AppData/Local/Kagayoi/Plumivox"))
        );
    }

    fn base_home() -> PathBuf {
        PathBuf::from(if cfg!(windows) { r"C:\home" } else { "/home" })
    }

    #[test]
    fn a_linked_directory_is_refused_without_writing() {
        let base = scratch("linked");
        let real = base.join("real");
        let root = base.join("state");
        fs::create_dir_all(&real).unwrap();
        fs::create_dir_all(&root).unwrap();
        make_directory_link(&root.join("sub"), &real);
        assert!(checked_directory(&root, "sub", false).is_err());
        assert!(checked_directory(&root, "sub", true).is_err());
        assert!(fs::read_dir(&real).unwrap().next().is_none());
    }

    #[test]
    fn a_safe_ancestor_alias_is_accepted_and_writes_to_the_real_folder() {
        let base = scratch("alias");
        let real = base.join("real-parent");
        let alias = base.join("alias-parent");
        fs::create_dir_all(real.join("state")).unwrap();
        make_directory_link(&alias, &real);
        let dir = checked_directory(&alias.join("state"), "sub", true)
            .unwrap()
            .unwrap();
        replace_file(&dir, "a.json", ".t-", b"x").unwrap();
        assert!(real.join("state").join("sub").join("a.json").is_file());
    }

    #[test]
    fn lock_file_reports_busy_while_held_by_another_handle() {
        let dir = scratch("lock");
        let path = dir.join("x.lock");
        let first = lock_file(&path).unwrap();
        assert!(matches!(first, Lock::Held(_)));
        assert!(matches!(lock_file(&path).unwrap(), Lock::Busy));
        drop(first);
        assert!(matches!(lock_file(&path).unwrap(), Lock::Held(_)));
    }

    mod validate_directory {
        use super::*;

        fn refused(path: &Path) -> bool {
            super::super::validate_directory(path).is_err()
        }

        #[test]
        fn a_relative_path_is_refused() {
            assert!(refused(Path::new("relative/dir")));
        }

        #[test]
        fn a_parent_component_is_refused() {
            let base = std::env::temp_dir();
            assert!(refused(&base.join("a").join("..").join("b")));
        }

        #[test]
        fn an_interior_dot_is_dropped_by_path_parsing_and_accepted() {
            let base = scratch("validate-dot");
            assert!(!refused(&base.join(".").join("b")));
        }

        #[test]
        fn a_filesystem_root_is_refused() {
            let root = std::env::temp_dir().ancestors().last().unwrap().to_owned();
            assert!(refused(&root));
        }

        #[test]
        fn the_claude_folder_of_the_host_is_refused() {
            let home = dirs::home_dir().unwrap();
            assert!(refused(&home.join(".claude")));
        }

        #[test]
        fn a_folder_inside_the_claude_folder_is_refused() {
            let home = dirs::home_dir().unwrap();
            assert!(refused(&home.join(".claude").join("plumivox")));
        }

        #[test]
        fn the_codex_folder_of_the_host_is_refused() {
            let home = dirs::home_dir().unwrap();
            assert!(refused(&home.join(".codex")));
        }

        #[test]
        fn an_agent_folder_name_outside_the_home_is_refused() {
            let base = std::env::temp_dir();
            assert!(refused(&base.join("elsewhere").join(".claude").join("x")));
        }

        #[test]
        fn the_source_checkout_is_refused() {
            assert!(refused(
                &Path::new(env!("CARGO_MANIFEST_DIR")).join("state")
            ));
        }

        #[test]
        fn a_link_that_resolves_into_a_refused_folder_is_refused() {
            let base = scratch("validate-link");
            let alias = base.join("alias");
            make_directory_link(&alias, Path::new(env!("CARGO_MANIFEST_DIR")));
            let refused = refused(&alias.join("state"));
            // Unix のシンボリックリンクはフォルダーを指していてもファイルとして消す。
            #[cfg(windows)]
            fs::remove_dir(&alias).unwrap();
            #[cfg(not(windows))]
            fs::remove_file(&alias).unwrap();
            assert!(refused);
        }

        #[test]
        fn a_regular_file_in_the_path_is_refused() {
            let base = scratch("validate-file");
            let file = base.join("file.txt");
            fs::write(&file, b"x").unwrap();
            assert!(refused(&file.join("state")));
        }

        #[test]
        fn a_new_folder_under_the_temp_folder_is_accepted() {
            let base = scratch("validate-ok");
            assert!(!refused(&base.join("not-yet-created")));
        }

        #[test]
        fn an_existing_folder_is_accepted() {
            let base = scratch("validate-existing");
            assert!(!refused(&base));
        }
    }

    #[test]
    fn private_directory_applies_the_owner_only_permission() {
        let dir = scratch("private");
        let canonical = normalized_canonical(&dir).unwrap();
        // Windows は適用後の保護付き DACL（所有者だけの1 ACE）まで private() が読み直して検証する。
        private_directory(&canonical).unwrap();
        // 通常ファイルには適用しない（フォルダーだけ）。
        let file = canonical.join("file.txt");
        fs::write(&file, b"x").unwrap();
        #[cfg(unix)]
        assert!(private_directory(&file).is_err());
    }

    #[test]
    fn new_private_file_never_overwrites_and_bounded_read_enforces_the_cap() {
        let dir = scratch("files");
        let path = dir.join("state.json");
        let mut file = new_private_file(&path).unwrap();
        std::io::Write::write_all(&mut file, b"{\"a\":1}").unwrap();
        drop(file);
        assert!(new_private_file(&path).is_err());
        assert_eq!(bounded_read(&path).unwrap(), b"{\"a\":1}");
        // 存在しないファイルは読み込みの失敗になる（呼び出し側が先に存在を確かめる）。
        assert!(bounded_read(&dir.join("missing")).is_err());
        let big = dir.join("big.json");
        fs::write(&big, vec![b'x'; MAX_BYTES as usize + 1]).unwrap();
        assert!(bounded_read(&big).is_err());
    }

    mod remove_temporaries {
        use super::*;

        #[test]
        fn removes_regular_files_with_the_prefix_and_tmp_suffix() {
            let dir = scratch("tmp-removed");
            let stale = dir.join(".t-0123456789abcdef.tmp");
            fs::write(&stale, b"x").unwrap();
            super::super::remove_temporaries(&dir, ".t-");
            assert!(!stale.exists());
        }

        #[test]
        fn keeps_files_that_miss_the_prefix_or_the_suffix_and_folders_named_like_one() {
            let dir = scratch("tmp-kept");
            let kept = [
                dir.join(".t-0123456789abcdef.txt"),
                dir.join("other.tmp"),
                dir.join("state.json"),
            ];
            for path in &kept {
                fs::write(path, b"x").unwrap();
            }
            let folder = dir.join(".t-folder.tmp");
            fs::create_dir(&folder).unwrap();
            super::super::remove_temporaries(&dir, ".t-");
            let survivors = kept
                .iter()
                .chain([&folder])
                .map(|path| path.exists())
                .collect::<Vec<_>>();
            assert_eq!(survivors, vec![true; 4]);
        }

        #[test]
        fn a_missing_folder_is_ignored() {
            let dir = scratch("tmp-missing");
            super::super::remove_temporaries(&dir.join("absent"), ".t-");
            assert!(!dir.join("absent").exists());
        }
    }

    mod replace_file {
        use super::*;

        #[test]
        fn replaces_an_existing_file_and_leaves_no_temporary() {
            let dir = scratch("replace-ok");
            fs::write(dir.join("a.json"), b"old").unwrap();
            replace_file(&dir, "a.json", ".t-", b"new").unwrap();
            let names = fs::read_dir(&*dir)
                .unwrap()
                .map(|entry| entry.unwrap().file_name().into_string().unwrap())
                .collect::<Vec<_>>();
            assert_eq!(
                (fs::read(dir.join("a.json")).unwrap(), names),
                (b"new".to_vec(), vec!["a.json".to_owned()])
            );
        }

        #[test]
        fn refuses_a_destination_that_is_not_a_regular_file_without_writing() {
            let dir = scratch("replace-folder");
            fs::create_dir(dir.join("a.json")).unwrap();
            let result = replace_file(&dir, "a.json", ".t-", b"new");
            let count = fs::read_dir(&*dir).unwrap().count();
            assert_eq!((result.is_err(), count), (true, 1));
        }
    }

    mod canonical_with_missing_tail {
        use super::*;

        #[test]
        fn appends_the_missing_names_to_the_canonical_existing_ancestor() {
            let base = scratch("tail");
            let expected = normalized_canonical(&base).unwrap().join("a").join("b");
            assert_eq!(
                canonical_with_missing_tail(&base.join("a").join("b")).unwrap(),
                expected
            );
        }

        #[test]
        fn resolves_a_linked_ancestor_to_its_real_folder() {
            let base = scratch("tail-link");
            let real = base.join("real");
            let alias = base.join("alias");
            fs::create_dir(&real).unwrap();
            make_directory_link(&alias, &real);
            let expected = normalized_canonical(&real).unwrap().join("new");
            assert_eq!(
                canonical_with_missing_tail(&alias.join("new")).unwrap(),
                expected
            );
        }
    }

    mod validate_ancestors {
        use super::*;

        #[test]
        fn a_regular_file_among_the_ancestors_is_refused() {
            let dir = scratch("anc-file");
            let file = dir.join("file.txt");
            fs::write(&file, b"x").unwrap();
            assert!(validate_ancestors(&file.join("child")).is_err());
        }

        #[test]
        fn missing_names_below_real_folders_are_accepted() {
            let dir = scratch("anc-missing");
            assert!(validate_ancestors(&dir.join("a").join("b")).is_ok());
        }
    }

    #[test]
    fn hash_is_lowercase_sha256_hex() {
        assert_eq!(
            hash("abc"),
            "ba7816bf8f01cfea414140de5dae2223b00361a396177a9cb410ff61f20015ad"
        );
    }
}
