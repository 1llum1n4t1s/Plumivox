//! Setup（Velopack）導入版の更新・登録の処理。
//!
//! # 目的
//! 利用者がコマンドを打たずに Setup で導入し、常に最新版で使えるようにする。共通仕様は
//! `D:\Dev\APP-DISTRIBUTION.md`（多プロセス型）、参考実装は Remnifold の `native/src/app_update.rs`。
//!
//! # 多プロセス型としての設計
//! Plumivox は、Claude Code・Codex のセッションごとに stdio の MCP が常駐する（導入先配下の実行ファイルが
//! 複数同時に動く）。
//! Velopack の適用（`Update.exe apply`）は導入先の自分以外の全プロセスを強制終了するため、
//! 日中に適用すると別セッションの MCP を巻き込む。そこで次のように分ける。
//! - 起動時の自動適用は全サブコマンドで切る（[`startup`]）。
//! - 確認と取得は、長く動く stdio MCP の別スレッドで行う（[`spawn_background`]）。取得だけで適用しない。
//! - 適用はログオン時の `--update-apply`（[`update_apply`]）だけ。導入先に他のプロセス（別セッションの MCP など）が
//!   無いことを確かめ、署名者を検証してから、再起動なしで適用する。
//! - Claude Code・Codex への MCP 登録とログオン時の適用の登録は、全 OS で [`registration`] が状態ファイル
//!   （`setup-registration.json`）とあわせて行う。Windows では Velopack のフック（install / updated /
//!   uninstall）からも呼び、いずれも必ず終了コード 0 で終える（フックの失敗でインストール・更新・
//!   アンインストールを止めない）。フックは CLI 1回を3秒で打ち切るため、登録が終わらなかった CLI は状態に
//!   「未完了」と残り、ログオン時の `--update-apply`・引数なしの起動・stdio 起動で（30秒の上限で）やり直す。
//!   macOS ではフックが呼ばれないため、これらの起動だけで登録し、解除は `--uninstall-setup --apply` で行う。
//!
//! # 保存先
//! 設定（`auto_update`）と確認・失敗時刻・診断ログ・排他用ロック・登録状態は、データフォルダー
//! （Windows `%LOCALAPPDATA%\Kagayoi\Plumivox`、macOS `~/Library/Application Support/Kagayoi/Plumivox`）の
//! 子 `app-update\` に置く。Velopack の導入先（`current\`）は更新で入れ替わるため使わない。
//! データフォルダー自体はセッション保存と同じ本人限定の手順（[`crate::storage::private_data_root`]）で作る。
//!
//! # フィード
//! 更新元の生成は [`update_source`] の1か所に閉じる。
use crate::connect;
use crate::locale::{shell_path, tr, tr_with};
use crate::storage::now_unix;
use serde_json::{Value, json};
use std::{
    fs,
    io::Write,
    path::{Path, PathBuf},
    sync::{
        Once, OnceLock,
        atomic::{AtomicBool, Ordering},
    },
    time::Duration,
};
use velopack::{
    ApplyWaitMode, UpdateCheck, UpdateManager, VelopackApp, VelopackAsset, VelopackAssetFeed,
    locator::{self, LocationContext, VelopackLocator},
    sources::UpdateSource,
};

mod logon;
pub(crate) mod process;
mod processes;
// 旧プラグインが有効なままかの検知（読み取りだけ）。
mod legacy;
// 登録の要否の判定と状態の読み書き（全 OS 共通）。
mod registration;
mod trust;
// テストでジャンクションを作る部品（統合テストと共用）。
#[cfg(all(test, windows))]
#[path = "../tests/windows_junction.rs"]
pub(crate) mod windows_junction;

/// このモジュールの失敗。利用者向けの短い説明だけを持つ（秘密値・提供元の生エラーを含めない）。
pub type Result<T> = std::result::Result<T, String>;

/// 本番の packId。`Plumivox` は既存の `%LOCALAPPDATA%\Plumivox`（旧 JavaScript 版などの作業フォルダー）と
/// 衝突するため使わない。Velopack の Windows の既定の導入先は `%LOCALAPPDATA%\<packId>`。
pub const PACK_ID: &str = "PlumivoxApp";
/// 本番の更新元。`releases.<channel>.json` と `*-full.nupkg` をここから配信する（チャネルは `win`、将来 `osx`）。
pub const FEED_URL: &str = "https://plumivox-updates.kagayoi.com/velopack";
/// データフォルダーの中の、この機能の状態フォルダー名。
pub const STATE_DIR_NAME: &str = "app-update";
/// 設定・確認時刻を保存するファイル名（状態フォルダー直下）。
pub const SETTINGS_FILE: &str = "app-update.json";
/// プロセス間の排他に使うファイル名（状態フォルダー直下）。
pub const LOCK_FILE: &str = "app-update.lock";
/// 診断用の小さなログ（フックと MCP の背景スレッドは標準出力を使えないため、結果の確認はこのファイルで行う）。
pub const LOG_FILE: &str = "app-update.log";
/// 前回の確認（成功・失敗のどちらも）からこの時間が過ぎるまでは、ネットワークへ出ない。
pub const CHECK_INTERVAL: Duration = Duration::from_secs(24 * 60 * 60);
/// 常駐中に「確認の時期か」を見直す間隔。壁時計で判定し直すので、スリープ明けや設定変更にも追随する。
pub const POLL_INTERVAL: Duration = Duration::from_secs(60 * 60);

/// 自動更新の設定と、前回の確認・失敗時刻。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct AutoUpdateSettings {
    /// 確認・取得・適用を自動で行うか。未設定は `true`（既定ON）。キー名は `auto_update`。
    pub auto_update: bool,
    /// 前回の確認に成功した時刻（UNIX秒）。
    pub last_checked_at: Option<u64>,
    /// 前回の確認に失敗した時刻（UNIX秒）。失敗しても24時間は再試行しない（起動の多い MCP が毎回通信しないため）。
    pub last_failed_at: Option<u64>,
    /// Claude Code・Codex への MCP の直接登録の方針。未設定・不正値は `auto`。キー名は `mcp_registration`。
    pub mcp_registration: McpRegistration,
    /// `mcp_registration` に不正な値があった（`auto` として扱い、登録時に診断ログへ残す）。
    pub mcp_registration_invalid: bool,
}

impl Default for AutoUpdateSettings {
    fn default() -> Self {
        Self {
            auto_update: true,
            last_checked_at: None,
            last_failed_at: None,
            mcp_registration: McpRegistration::Auto,
            mcp_registration_invalid: false,
        }
    }
}

/// MCP の直接登録の方針（`app-update.json` の `mcp_registration`）。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum McpRegistration {
    /// Toolport ゲートウェイが既に提供していれば直接登録を省き、そうでなければ直接登録する（既定）。
    Auto,
    /// 常に直接登録する。
    Direct,
    /// 自動の追加・修復をしない（アンインストール時の解除は続ける）。
    Off,
}

impl McpRegistration {
    fn parse(value: Option<&Value>) -> (Self, bool) {
        match value {
            None | Some(Value::Null) => (Self::Auto, false),
            Some(Value::String(text)) => match text.as_str() {
                "auto" => (Self::Auto, false),
                "direct" => (Self::Direct, false),
                "off" => (Self::Off, false),
                _ => (Self::Auto, true),
            },
            Some(_) => (Self::Auto, true),
        }
    }
}

/// 先頭の UTF-8 BOM を外す（手編集するエディターが付けることがあり、付いたままだと JSON として読めない）。
pub(crate) fn without_bom(bytes: &[u8]) -> &[u8] {
    bytes.strip_prefix(b"\xef\xbb\xbf").unwrap_or(bytes)
}

/// JSON から設定を作る。壊れた JSON・型の違う項目は項目ごとに既定値へ戻し、決して失敗しない
/// （更新機能の不調で MCP やフックを止めないため）。
pub fn parse_settings(bytes: &[u8]) -> AutoUpdateSettings {
    let Ok(value) = serde_json::from_slice::<Value>(without_bom(bytes)) else {
        return AutoUpdateSettings::default();
    };
    let (mcp_registration, mcp_registration_invalid) =
        McpRegistration::parse(value.get("mcp_registration"));
    AutoUpdateSettings {
        auto_update: value
            .get("auto_update")
            .and_then(Value::as_bool)
            .unwrap_or(true),
        last_checked_at: value.get("last_checked_at").and_then(Value::as_u64),
        last_failed_at: value.get("last_failed_at").and_then(Value::as_u64),
        mcp_registration,
        mcp_registration_invalid,
    }
}

/// 状態フォルダーから設定を読む。無い・読めない・通常ファイルでない場合は既定値。
pub fn load_settings(state_dir: &Path) -> AutoUpdateSettings {
    let path = state_dir.join(SETTINGS_FILE);
    match fs::symlink_metadata(&path) {
        Ok(meta) if meta.is_file() => fs::read(&path)
            .map(|bytes| parse_settings(&bytes))
            .unwrap_or_default(),
        _ => AutoUpdateSettings::default(),
    }
}

/// 同じフォルダーの一時ファイルへ書いてから置き換える（読み手が書きかけの内容を見ないため）。
/// 書き込み側は排他ロックの保持者だけなので、一時ファイル名は乱数で衝突を避けるだけで足りる。
pub(crate) fn atomic_write(path: &Path, bytes: &[u8]) -> Result<()> {
    let parent = path
        .parent()
        .ok_or_else(|| "The state file has no parent folder.".to_string())?;
    let temporary = parent.join(format!(".plumivox-{:016x}.tmp", rand::random::<u64>()));
    let written = (|| -> std::io::Result<()> {
        let mut file = fs::OpenOptions::new()
            .write(true)
            .create_new(true)
            .open(&temporary)?;
        file.write_all(bytes)?;
        file.sync_all()?;
        drop(file);
        fs::rename(&temporary, path)
    })();
    if written.is_err() {
        let _ = fs::remove_file(&temporary);
    }
    written.map_err(|_| "The state file could not be written.".to_string())
}

/// 時刻の1項目だけを書き換える。ファイルにある他のキー（利用者が足した項目を含む）は保つ。
/// 書き込み側は排他ロックの保持者だけなので、読み取り→変更→原子的置換で足りる。
fn record_time(state_dir: &Path, key: &str, now: u64) -> Result<()> {
    let path = state_dir.join(SETTINGS_FILE);
    let unreadable = || "The update settings could not be read.".to_string();
    let mut value = match fs::symlink_metadata(&path) {
        // 読めないだけのファイルは上書きしない（利用者の設定を失わないため）。
        Ok(meta) if meta.is_file() => {
            let bytes = fs::read(&path).map_err(|_| unreadable())?;
            serde_json::from_slice::<Value>(without_bom(&bytes))
                .ok()
                .filter(Value::is_object)
                .unwrap_or_else(|| {
                    log_line("auto-update: app-update.json was not valid JSON; recreated");
                    json!({})
                })
        }
        Ok(_) => return Err("The update settings path is not a regular file.".into()),
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => json!({}),
        Err(_) => return Err(unreadable()),
    };
    value[key] = json!(now);
    let mut bytes = serde_json::to_vec_pretty(&value).map_err(|_| "JSON".to_string())?;
    bytes.push(b'\n');
    atomic_write(&path, &bytes)
}

/// 前回の時刻から24時間以上たったか。未記録と、未来の時刻（時計の巻き戻し・手編集）は「時期」とみなす
/// （永久に確認しなくなるのを避けるため）。
pub fn is_due(last: Option<u64>, now: u64) -> bool {
    match last {
        None => true,
        Some(last) if last > now => true,
        Some(last) => now - last >= CHECK_INTERVAL.as_secs(),
    }
}

/// 自動で確認・取得をするべきか。ON で、成功時刻と失敗時刻の両方が24時間より前のときだけ真。
pub fn should_check(settings: &AutoUpdateSettings, now: u64) -> bool {
    settings.auto_update
        && is_due(settings.last_checked_at, now)
        && is_due(settings.last_failed_at, now)
}

/// 更新元を作る。公開先を変えるときはこの関数だけを差し替える。
///
/// `update-feed-test` 機能付きのビルドに限り、環境変数 `PLUMIVOX_UPDATE_FEED_DIR` の
/// ローカルフォルダーを更新元にできる（隔離した E2E 検証用。本番ビルドにこの分岐は残らない）。
fn update_source() -> Box<dyn UpdateSource> {
    Box::new(VerifiedSource(feed_source()))
}

/// 取得の直後に署名者を確かめる更新元。Velopack は取得を終えると、nupkg 内の Squirrel.exe で導入先の
/// Update.exe を置き換えるため、適用の直前の検証だけでは間に合わない。
struct VerifiedSource(Box<dyn UpdateSource>);

impl UpdateSource for VerifiedSource {
    fn get_release_feed(
        &self,
        channel: &str,
        app: &velopack::bundle::Manifest,
        staged_user_id: &str,
    ) -> std::result::Result<VelopackAssetFeed, velopack::Error> {
        let mut feed = self.0.get_release_feed(channel, app, staged_user_id)?;
        // 差分は組み立て後のパッケージを展開前に検証できないので使わせない（正規の梱包は `--delta None`）。
        feed.Assets
            .retain(|asset| !asset.Type.eq_ignore_ascii_case("Delta"));
        Ok(feed)
    }

    fn download_release_entry(
        &self,
        asset: &VelopackAsset,
        local_file: &Path,
        progress_sender: Option<std::sync::mpsc::Sender<i16>>,
    ) -> std::result::Result<(), velopack::Error> {
        self.0
            .download_release_entry(asset, local_file, progress_sender)?;
        trust::verify_package(local_file).map_err(|error| {
            // 拒否した取得物は残さない。
            let _ = fs::remove_file(local_file);
            log_line(&format!("auto-update: refused: {error}"));
            velopack::Error::Other(error)
        })
    }
}

fn feed_source() -> Box<dyn UpdateSource> {
    #[cfg(feature = "update-feed-test")]
    if let Some(directory) = std::env::var_os("PLUMIVOX_UPDATE_FEED_DIR").filter(|v| !v.is_empty())
    {
        return Box::new(velopack::sources::FileSource::new(PathBuf::from(directory)));
    }
    Box::new(velopack::sources::HttpSource::new(FEED_URL))
}

/// Velopack 管理下（Setup で導入された `current\` 配下）なら、その配置情報。
/// 開発ビルドやプラグイン（`dist/`）経路の起動では None（その場合、このモジュールは何もしない）。
pub(crate) fn locate() -> Option<VelopackLocator> {
    locator::auto_locate_app_manifest(LocationContext::FromCurrentExe).ok()
}

/// Setup（Velopack）で導入されたビルドか。直接起動の案内（[`welcome`]）を出してよいかの判定に使う。
pub fn is_managed() -> bool {
    locate().is_some()
}

fn manager() -> Result<UpdateManager> {
    UpdateManager::new_boxed(update_source(), None, None)
        .map_err(|_| "The Velopack update manager is unavailable.".to_string())
}

/// 状態フォルダー（データフォルダーの子 `app-update`）。作れなければ None（このとき状態を残せないので、
/// 登録・確認・適用はいずれも何もしない側へ倒す）。プロセス内で一度だけ決める（環境変数は起動時に固定）。
pub(crate) fn state_dir() -> Option<PathBuf> {
    static DIR: OnceLock<Option<PathBuf>> = OnceLock::new();
    DIR.get_or_init(|| {
        let root = crate::storage::private_data_root()?;
        let dir = root.join(STATE_DIR_NAME);
        create_private_dir(&dir, "update state").ok()?;
        Some(dir)
    })
    .clone()
}

/// 状態フォルダーを作る。Windows は親（本人限定 DACL）を継承し、Unix は 0700 で作る
/// （macOS のセットアップは他者が読める階層を `ACL_UNSAFE` として拒否するため）。
/// 新しく作ったときは `Ok(true)`、既にあるフォルダーなら `Ok(false)`。`what` は拒否時のログの主語。
fn create_private_dir(dir: &Path, what: &str) -> std::io::Result<bool> {
    match fs::symlink_metadata(dir) {
        Ok(meta) if meta.is_dir() && !crate::storage::is_link(&meta) => return Ok(false),
        Ok(_) => {
            return Err(std::io::Error::other(format!(
                "the {what} path is not a directory"
            )));
        }
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => {}
        Err(error) => return Err(error),
    }
    #[cfg(unix)]
    {
        use std::os::unix::fs::DirBuilderExt;
        fs::DirBuilder::new().mode(0o700).create(dir)?;
    }
    #[cfg(not(unix))]
    {
        fs::create_dir(dir)?;
    }
    Ok(true)
}

/// 診断ログへ1行足す。失敗は無視し（ログのために本処理を失敗させない）、肥大化したら作り直す。
/// 秘密値は扱わない（パス・版・状態の短い文言だけを書く）。
pub(crate) fn log_line(message: &str) {
    // 単体テストが、本人の導入先の診断ログへ偽の記録を残さないようにする。
    if cfg!(test) {
        return;
    }
    let Some(dir) = state_dir() else {
        return;
    };
    let path = dir.join(LOG_FILE);
    if fs::metadata(&path).is_ok_and(|meta| meta.len() > 64 * 1024) {
        let _ = fs::remove_file(&path);
    }
    if let Ok(mut file) = fs::OpenOptions::new().create(true).append(true).open(&path) {
        let _ = writeln!(file, "{} {message}", now_unix());
    }
}

// ───────────────────────── 起動時の Velopack 処理 ─────────────────────────

/// 起動直後の結果。
pub struct Startup {
    /// Setup 直後の初回起動か（Velopack の firstrun）。
    pub first_run: bool,
}

/// フックの処理を実行し、成否にかかわらず戻る（panic も飲み込む）。Velopack は処理の後に必ず
/// 終了コード 0 でプロセスを終えるため、ここで失敗を外へ出さない。
fn guarded(label: &str, work: impl FnOnce()) {
    if std::panic::catch_unwind(std::panic::AssertUnwindSafe(work)).is_err() {
        log_line(&format!("{label}: unexpected failure"));
    }
}

/// 登録が使う導入情報（登録する実行ファイル・packId・版）。
pub(crate) struct SetupContext {
    /// Claude Code・Codex とログオン時の適用に登録する実行ファイル。Windows は `current\plumivox.exe`、
    /// macOS は `.app/Contents/MacOS/plumivox`。
    pub(crate) executable: PathBuf,
    pub(crate) app_id: String,
    pub(crate) version: String,
}

impl SetupContext {
    fn detect() -> Option<Self> {
        let locator = locate()?;
        Some(Self {
            executable: locator.get_main_exe_path(),
            app_id: locator.get_manifest_id(),
            version: locator.get_manifest_version_full_string(),
        })
    }
}

/// インストール・更新の直後の登録（Windows のフック）。`fresh`（インストール）のときは前回の状態を忘れ、
/// Claude Code・Codex とログオン時の適用を全て確かめ直す。更新では [`registration::plan`] のとおり、
/// ログオン時の適用だけを張り直し、MCP の登録はパスが同じなら CLI を呼ばない（使用中のセッションの
/// 登録を外して付け直さない）。CLI は1回3秒で打ち切り（フックの時間制限のため）、終わらなかった CLI は状態に
/// 未完了と残して、ログオン時の `--update-apply` などでやり直す。
#[cfg_attr(not(windows), allow(dead_code))]
fn register_everything(label: &str, fresh: bool) {
    // 管理外のビルドでは何もしない（診断ログのためにデータフォルダーを作らない）。
    let Some(context) = SetupContext::detect() else {
        return;
    };
    let Some(dir) = state_dir() else {
        return;
    };
    if fresh && let Err(error) = registration::forget(&dir) {
        log_line(&format!(
            "{label}: previous registration state not reset: {error}"
        ));
    }
    ensure_browser_root(label);
    // 更新フックは「解除中」の印を消して登録し直す（導入では上の forget で消える）。
    resume_registration(&dir, label);
    registration::ensure(&dir, &context, label);
}

/// 解除に失敗して残った「解除中」の印を消す。
fn resume_registration(dir: &Path, label: &str) {
    if let Err(error) = registration::resume(dir) {
        log_line(&format!(
            "{label}: unregistration mark not cleared: {error}"
        ));
    }
}

/// 状態ルートの下の `browser` フォルダー（ブラウザのプロファイルの親）を、Setup の導入フックで先に作る。
/// Claude デスクトップ（MSIX）の中のプロセスは、`AppData\Local` 直下の新規フォルダーが専用領域へ送られ、
/// 外から見えなくなる。導入フックは Setup 自身のプロセスで動くので、ここで作れば本物の場所に入る
/// （`--setup` や初回のログインが MSIX の中で動いても、既にある本物のフォルダーを使う）。
/// 失敗は診断ログに残すだけで、登録は止めない。
#[cfg_attr(not(windows), allow(dead_code))]
fn ensure_browser_root(label: &str) {
    // 状態ルートは `state_dir` と同じく既定の場所だけを使い（`PLUMIVOX_STATE_DIR` は見ない）、
    // 検査と本人限定化を済ませたものを受け取る。
    let Some(root) = crate::storage::private_data_root() else {
        return;
    };
    let browser = root.join("browser");
    let other = |message: &str| std::io::Error::other(message.to_owned());
    let result = crate::storage::validate_directory(&browser)
        .map_err(|_| other("the browser folder location is not allowed"))
        .and_then(|()| create_private_dir(&browser, "browser folder"))
        .and_then(|created| {
            if created {
                crate::storage::private_directory(&browser)
                    .map_err(|_| other("the browser folder could not be made private"))
            } else {
                Ok(())
            }
        });
    if let Err(error) = result {
        log_line(&format!("{label}: browser folder not created: {error}"));
    }
}

/// アンインストール前の解除。Claude Code・Codex の登録とログオン時の適用を外す。
#[cfg_attr(not(windows), allow(dead_code))]
fn unregister_everything() {
    let Some(context) = SetupContext::detect() else {
        return;
    };
    // フックは全体で30秒で打ち切られる。後ろの CLI の解除の時間を残すため、登録の終了待ちは CLI 1回分まで。
    for line in unregister_context(&context, connect::HOOK_CLI_TIMEOUT).0 {
        log_line(&format!("uninstall: {line}"));
    }
}

/// 解除の本体。結果を人が読める行で返す（フックは診断ログへ、`--uninstall-setup` は標準出力へ出す）。
/// データフォルダー（設定・セッション・この機能の設定）は消さない。2つ目の値は、失敗があったか。
fn unregister_context(context: &SetupContext, lock_wait: Duration) -> (Vec<String>, bool) {
    let mut lines = Vec::new();
    let mut failed = false;
    let dir = state_dir();
    // 進行中の登録（[`registration::ensure`]）が終わるのを待ち、解除が終わるまでロックを持つ。取れなくても
    // 解除は試み、上書きされ得るので失敗に数える。
    let lock = dir
        .as_deref()
        .and_then(|dir| wait_lock_named(dir, registration::LOCK_FILE, lock_wait));
    if dir.is_some() && lock.is_none() {
        failed = true;
        lines.push("registration lock not acquired; a registration may still be running".into());
    }
    // 登録時の綴りは、状態を忘れる前に読む。
    let saved = dir.as_deref().and_then(|dir| {
        registration::saved_spelling(&registration::load(dir), &context.executable)
    });
    // 解除が終わるまで、MCP の起動や `--update-apply` が登録し直さないようにする。
    if let Some(dir) = &dir
        && let Err(error) = registration::suspend(dir, &context.executable)
    {
        log_line(&format!("uninstall: unregistration not marked: {error}"));
    }
    // ログオン時の適用の解除（一瞬で終わる）を先に行い、時間がかかりうる CLI の解除を後ろに置く。
    lines.push(
        match logon::unregister(&context.app_id, &context.executable) {
            Ok(removed) => format!("logon apply removed={removed}"),
            Err(error) => {
                failed = true;
                format!("logon apply failed: {error}")
            }
        },
    );
    let (tool_lines, tool_failed) =
        connect::unregister_for_setup(&context.executable, saved.as_deref());
    lines.extend(tool_lines);
    failed |= tool_failed;
    // 次に導入したときに登録し直すよう、登録の状態を忘れる。失敗が残れば、再実行で別の綴りも
    // 見つけられるように状態と「解除中」の印を残す。
    if !failed
        && let Some(dir) = &dir
        && let Err(error) = registration::forget(dir)
    {
        failed = true;
        lines.push(format!("registration state not removed: {error}"));
    }
    (lines, failed)
}

/// Setup 版で、登録が今の自分を指していなければ（または前回終わらなかった CLI があれば）登録する
/// （[`registration`]）。引数なしの起動、stdio MCP の背景スレッド、ログオン時の `--update-apply` から呼ぶ。
/// Windows ではフックの3秒の打ち切りで終わらなかった登録をここで完了させる（フック以外なので CLI の上限を
/// 長めにする）。普段は状態ファイルを読むだけで終わる。Velopack 管理外のビルドでは何もしない。
/// panic しても呼び出し元（MCP・案内・適用）を止めない。
pub fn ensure_registered() {
    // プロセスで1回だけ行う。引数なしの起動では main のスレッドと stdio の背景スレッドの両方が呼ぶため、
    // 後から呼んだ側は終わるまで待つ（終了前の join が、実際に登録している側を待てるように）。
    static ONCE: Once = Once::new();
    ONCE.call_once(|| {
        if let Some(context) = SetupContext::detect()
            && let Some(dir) = state_dir()
        {
            connect::set_cli_timeout(connect::RETRY_CLI_TIMEOUT);
            guarded("register", || {
                // 引数なしの明示の起動は、解除をやめて使い続ける意思とみなす。
                if std::env::args_os().len() <= 1 {
                    resume_registration(&dir, "register");
                }
                registration::ensure(&dir, &context, "register")
            });
        }
    });
}

/// Setup 版の解除（`plumivox --uninstall-setup [--apply]`）。macOS には Velopack のアンインストーラーが
/// 無いため、利用者が .app をゴミ箱へ入れる前にこれを実行する。Windows でも、アンインストーラーと同じ解除を
/// 手動で行える。`--apply` が無ければ、何を外すかを示すだけで何も変えない。
pub fn uninstall_setup(args: &[String]) -> Result<Value> {
    let mut apply = false;
    for arg in args {
        match arg.as_str() {
            "--apply" => apply = true,
            "--help" | "-h" => {
                // 端末の利用者が読む説明は利用者の言語で出す（キー名と status は機械向けに固定）。
                return Ok(json!({
                    "usage": "plumivox --uninstall-setup [--apply]",
                    "description": tr("uninstall.help")
                }));
            }
            _ => {
                return Err(tr("uninstall.invalid_option").into());
            }
        }
    }
    let Some(context) = SetupContext::detect() else {
        return Ok(json!({
            "status": "unmanaged",
            "reason": tr("uninstall.unmanaged")
        }));
    };
    let mut result = json!({
        "executable": context.executable,
        "appId": context.app_id,
        "logonEntry": logon::describe(&context.app_id),
        "applied": apply,
    });
    if !apply {
        result["status"] = json!("planned");
        result["next"] = json!(tr("uninstall.next_planned"));
        return Ok(result);
    }
    // Velopack の打ち切りが無いので、フックより長い上限で CLI を呼ぶ。
    connect::set_cli_timeout(connect::RETRY_CLI_TIMEOUT);
    let (lines, failed) = unregister_context(&context, connect::RETRY_CLI_TIMEOUT);
    log_line(&format!("uninstall-setup: {}", lines.join("; ")));
    let (status, next) = if failed {
        ("incomplete", tr("uninstall.next_incomplete"))
    } else {
        ("removed", tr("uninstall.next_removed"))
    };
    result["status"] = json!(status);
    result["results"] = json!(lines);
    result["next"] = json!(next);
    Ok(result)
}

/// `main()` の最初（引数の解析・tokio ランタイムの作成より前）に、全サブコマンド共通で呼ぶ。
///
/// - 起動時の自動適用を切る（多プロセス型のため。適用は `--update-apply` だけが行う）。
/// - Velopack のフック引数（`--veloapp-*`）は、ここで処理して終了コード 0 で終える。
/// - 管理外のビルドでは、Velopack 側が何もせずに戻る。
/// - Velopack は環境変数（初回起動の印）を消すため、スレッドを作る前の同期の main から呼ぶ。
pub fn startup() -> Startup {
    let first_run = AtomicBool::new(false);
    let mut app = VelopackApp::build().set_auto_apply_on_startup(false);
    // 高速フックは Windows だけが呼ぶ（crate 側でも登録関数が Windows 限定）。macOS の登録は
    // 引数なし・stdio の起動時に ensure_registered / spawn_background が行う。
    #[cfg(windows)]
    {
        app = app
            .on_after_install_fast_callback(|_| {
                guarded("install", || register_everything("install", true))
            })
            .on_after_update_fast_callback(|_| {
                guarded("updated", || register_everything("updated", false))
            })
            .on_before_uninstall_fast_callback(|_| guarded("uninstall", unregister_everything));
    }
    app = app.on_first_run(|_| first_run.store(true, Ordering::SeqCst));
    app.run();
    Startup {
        first_run: first_run.load(Ordering::SeqCst),
    }
}

// ───────────────────────── 背景の確認・取得 ─────────────────────────

/// 状態フォルダーの指定のロックファイルを try-lock する。保持はファイルを閉じるまで（プロセスの終了を含む）。
/// 他のプロセスが保持していれば None（その場合は何もしない）。
pub(crate) fn try_lock_named(state_dir: &Path, name: &str) -> Option<fs::File> {
    let file = fs::OpenOptions::new()
        .create(true)
        .truncate(false)
        .write(true)
        .open(state_dir.join(name))
        .ok()?;
    file.try_lock().ok()?;
    Some(file)
}

/// [`try_lock_named`] を、取れるまで `limit` を上限に繰り返す。
fn wait_lock_named(state_dir: &Path, name: &str, limit: Duration) -> Option<fs::File> {
    let started = std::time::Instant::now();
    loop {
        let lock = try_lock_named(state_dir, name);
        if lock.is_some() || started.elapsed() >= limit {
            return lock;
        }
        std::thread::sleep(Duration::from_millis(50));
    }
}

/// 同じ名前の取得済みファイルが検証に通らなければ消す。Velopack は同名のファイルがあると中身を見ずに
/// 取得済みとするため、壊れたファイルは次の版まで残ってしまう。消せなければ失敗にする。
fn discard_broken_package(
    packages: &Path,
    file_name: &str,
    verify: impl FnOnce(&Path) -> Result<()>,
) -> Result<()> {
    let failed = || "The broken update package could not be removed.".to_string();
    // packages 直下の単一のファイル名だけを扱う。
    if file_name.contains(['/', '\\', ':'])
        || Path::new(file_name).file_name() != Some(std::ffi::OsStr::new(file_name))
    {
        return Err("The update package name is not a plain file name.".into());
    }
    let package = packages.join(file_name);
    match fs::symlink_metadata(&package) {
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => Ok(()),
        Ok(meta) if meta.is_file() && !crate::storage::is_link(&meta) => match verify(&package) {
            Ok(()) => Ok(()),
            Err(error) => {
                log_line(&format!(
                    "download: discarding the previous package: {error}"
                ));
                fs::remove_file(&package).map_err(|_| failed())
            }
        },
        _ => Err(failed()),
    }
}

/// 確認・取得を1回行う。新版があれば取得だけして、適用はしない。
fn check_and_download() -> Result<String> {
    let manager = manager()?;
    let check = manager
        .check_for_updates()
        .map_err(|_| "The update feed could not be checked.".to_string())?;
    Ok(match check {
        UpdateCheck::UpdateAvailable(info) => {
            let packages = locate()
                .ok_or_else(|| "The Velopack install folder is unavailable.".to_string())?
                .get_packages_dir();
            discard_broken_package(
                &packages,
                &info.TargetFullRelease.FileName,
                trust::verify_package,
            )?;
            // 取得済みなら即座に戻る。Velopack が .partial から原子的に確定し、フィードのハッシュを照合する。
            manager
                .download_updates(&info, None)
                .map_err(|_| "The update package could not be downloaded.".to_string())?;
            format!(
                "downloaded {}; it is applied at the next logon",
                info.TargetFullRelease.Version
            )
        }
        UpdateCheck::NoUpdateAvailable => "up to date".to_owned(),
        UpdateCheck::RemoteIsEmpty => "the update feed is empty".to_owned(),
    })
}

/// 時期なら、ロックを取って確認・取得する。結果は設定ファイルに記録する。
fn background_cycle(state_dir: &Path) {
    if !should_check(&load_settings(state_dir), now_unix()) {
        return;
    }
    // 他のセッションが確認・取得中なら何もしない（二重取得しない）。
    let Some(_lock) = try_lock_named(state_dir, LOCK_FILE) else {
        return;
    };
    // ロックを取る間に、別のプロセスが確認を終えていることがある。読み直して判定し直す。
    if !should_check(&load_settings(state_dir), now_unix()) {
        return;
    }
    match check_and_download() {
        Ok(message) => {
            let _ = record_time(state_dir, "last_checked_at", now_unix());
            log_line(&format!("auto-update: {message}"));
        }
        Err(error) => {
            // 失敗した時刻も記録し、24時間は再試行しない。現行版で動き続ける。
            let _ = record_time(state_dir, "last_failed_at", now_unix());
            log_line(&format!("auto-update failed: {error}"));
        }
    }
}

/// stdio MCP の起動後に、確認・取得の専用スレッドを始める。Velopack 管理外では何もしない。
///
/// 標準出力は MCP のプロトコル専用のため、このスレッドは何も出力しない（結果は診断ログだけ）。
/// プロセスの終了で一緒に止まるので join しない。呼び出しは stdio の起動ごとに1回だけにする。
pub fn spawn_background() {
    if locate().is_none() {
        return;
    }
    let Some(state_dir) = state_dir() else {
        return;
    };
    let spawned = std::thread::Builder::new()
        .name("plumivox-auto-update".into())
        .spawn(move || {
            // まず登録が今の自分を指しているか（Windows ではフックで終わらなかった CLI が無いか）を確かめる
            // （普段は状態ファイルを読むだけで終わる）。MCP の応答を遅らせないよう、このスレッドで行う。
            ensure_registered();
            loop {
                // panic しても MCP 本体へは波及させない（このスレッドだけが止まる）。
                if std::panic::catch_unwind(|| background_cycle(&state_dir)).is_err() {
                    log_line("auto-update: unexpected failure");
                }
                std::thread::sleep(POLL_INTERVAL);
            }
        });
    if spawned.is_err() {
        log_line("auto-update thread could not start");
    }
}

// ───────────────────────── ログオン時の適用 ─────────────────────────

/// `--update-apply` の結果。
#[derive(Debug, PartialEq, Eq)]
pub enum ApplyOutcome {
    /// Velopack 管理外（開発ビルド・プラグイン経路）。
    Unmanaged,
    /// 設定で自動更新が切られている。
    Disabled,
    /// 保留中の更新が無い。
    NothingPending,
    /// 導入先から他のプロセス（別セッションの MCP など）が動いているか、確認・取得の最中のため、適用しなかった
    /// （次のログオンに回す）。
    Busy(Vec<u32>),
    /// 署名者などの検証に通らず、適用しなかった。
    Untrusted(String),
    /// 適用を Update.exe に依頼した（このプロセスの終了を待って入れ替わる。再起動しない）。
    Applied(String),
}

impl ApplyOutcome {
    /// 標準出力へ1行で出す JSON。
    pub fn to_json(&self) -> Value {
        match self {
            Self::Unmanaged => json!({"status":"unmanaged"}),
            Self::Disabled => json!({"status":"disabled"}),
            Self::NothingPending => json!({"status":"nothingPending"}),
            Self::Busy(pids) => json!({"status":"busy","processes":pids.len()}),
            Self::Untrusted(reason) => json!({"status":"untrusted","reason":reason}),
            Self::Applied(version) => json!({"status":"applied","version":version}),
        }
    }
}

/// 適用してはいけない理由。他のプロセスの有無を確かめ、パッケージを検証し、検証に時間がかかる間に起動した
/// プロセスを止めないよう、適用の依頼の直前にもう一度プロセスを確かめる。適用してよければ None。
fn apply_blocker(
    mut others: impl FnMut() -> Result<Vec<u32>>,
    verify: impl FnOnce() -> Result<Option<ApplyOutcome>>,
) -> Result<Option<ApplyOutcome>> {
    let mut busy = || -> Result<Option<ApplyOutcome>> {
        let others = others()?;
        if others.is_empty() {
            return Ok(None);
        }
        log_line(&format!(
            "update-apply: skipped, {} other process(es) are running from the install folder",
            others.len()
        ));
        Ok(Some(ApplyOutcome::Busy(others)))
    };
    if let Some(outcome) = busy()? {
        return Ok(Some(outcome));
    }
    if let Some(outcome) = verify()? {
        return Ok(Some(outcome));
    }
    busy()
}

/// 保留中の更新を、安全な場合だけ適用する。強制終了も再起動もしない。
pub fn update_apply() -> Result<ApplyOutcome> {
    let Some(locator) = locate() else {
        return Ok(ApplyOutcome::Unmanaged);
    };
    // ログオンのたびに、登録が残っているか（フックで終わらなかった CLI が無いか）を確かめて直す。
    // MCP の登録が消えていると Claude Code・Codex が MCP を起動しないため、ここが確実な再試行の機会になる。
    // 自動更新の設定とは関係なく行う。
    ensure_registered();
    let state_dir =
        state_dir().ok_or_else(|| "The update state folder is unavailable.".to_string())?;
    if !load_settings(&state_dir).auto_update {
        return Ok(ApplyOutcome::Disabled);
    }
    // 確認・取得は同じロックの中で取得物を消すことがあるので、適用と重ねない。持たれていれば次の機会に回す。
    // ロックはこの関数から戻るまで持つ。
    let Some(_lock) = try_lock_named(&state_dir, LOCK_FILE) else {
        log_line("update-apply: skipped, an update check or download is in progress");
        return Ok(ApplyOutcome::Busy(Vec::new()));
    };
    let manager = manager()?;
    let Some(pending) = manager.get_update_pending_restart() else {
        return Ok(ApplyOutcome::NothingPending);
    };
    // 導入先から動いている自分以外のプロセスが1つでもあれば、適用しない。適用は全て強制終了してしまう。
    // 別セッションの MCP も current_exe（導入先配下）から動いているので、ここで数えられる。
    let root = locator.get_root_dir();
    let blocker = apply_blocker(
        || {
            processes::others_in(&root, std::process::id())
                .map_err(|_| "The running processes could not be listed.".to_string())
        },
        || {
            let package = locator.get_packages_dir().join(&pending.FileName);
            if !package.is_file() {
                return Err("The pending update package is missing.".into());
            }
            Ok(trust::verify_package(&package).err().map(|error| {
                log_line(&format!("update-apply: refused: {error}"));
                ApplyOutcome::Untrusted(error)
            }))
        },
    )?;
    if let Some(outcome) = blocker {
        return Ok(outcome);
    }
    // このプロセスの終了を待って適用し、再起動しない。Update.exe は別プロセスとして続行する。
    manager
        .unsafe_apply_updates(
            &pending,
            true,
            ApplyWaitMode::WaitPid(std::process::id()),
            false,
            Vec::<String>::new(),
        )
        .map_err(|_| "The update could not be handed to the Velopack updater.".to_string())?;
    log_line(&format!("update-apply: applying {}", pending.Version));
    Ok(ApplyOutcome::Applied(pending.Version.clone()))
}

// ───────────────────────── 案内（初回起動・引数なしの対話起動） ─────────────────────────

/// 利用者が直接起動したとき（Setup 直後の初回起動、スタートメニュー・端末からの引数なし起動）の案内。
/// MCP として stdin を待たず、導入済み・登録済みであることと次の手順を示す。
/// 秘密値を扱う `--setup` は自動では始めず、実行するコマンドを示すだけにする（端末からの明示の実行に任せる）。
pub fn welcome(first_run: bool) {
    use std::io::{BufRead, IsTerminal};
    let executable = SetupContext::detect()
        .map(|context| context.executable)
        .or_else(|| std::env::current_exe().ok())
        .unwrap_or_else(|| PathBuf::from("plumivox"));
    // 案内は人が読むので、利用者の言語の辞書から引く（MCP の経路ではないので言語判定を走らせてよい）。
    println!("{}", tr("welcome.installed"));
    // 直前の ensure_registered が残した状態を読み、登録できたものだけを「済み」と伝える。
    let state_directory = state_dir();
    let (state, mode, log) = match &state_directory {
        Some(dir) => (
            registration::load(dir),
            load_settings(dir).mcp_registration,
            dir.join(LOG_FILE).display().to_string(),
        ),
        None => (
            Default::default(),
            McpRegistration::Auto,
            LOG_FILE.to_string(),
        ),
    };
    for line in registration_lines(&state, mode, &executable, &log, connect::cli_available) {
        println!("{line}");
    }
    // 旧プラグイン（Codex・Claude Code）が有効なままなら、二重起動を避ける案内を出す（設定は書き換えない）。
    let legacy_tools = legacy::tool_labels(&legacy::detect());
    if !legacy_tools.is_empty() {
        println!(
            "{}",
            tr_with(
                "welcome.legacy_plugin",
                &[("tools", &legacy_tools.join(", "))]
            )
        );
    }
    // 状態で `toolport-foreign`（Toolport が別の実行ファイルで提供していて直接登録を省いた）のクライアントだけ、
    // 向け直しを案内する。表示する command は判定の結果から取る。
    let own = executable.display().to_string();
    let foreign = state_dir()
        .map(|dir| registration::foreign_servers(&dir, &own))
        .unwrap_or_default();
    for (client, command) in foreign {
        println!(
            "{}",
            tr_with(
                "welcome.toolport_foreign",
                &[
                    ("client", client),
                    ("command", &command),
                    ("executable", &own)
                ]
            )
        );
    }
    let settings_hint = state_dir()
        .map(|dir| dir.join(SETTINGS_FILE).display().to_string())
        .unwrap_or_else(|| SETTINGS_FILE.to_string());
    println!(
        "{}",
        tr_with("welcome.updates", &[("settings", &settings_hint)])
    );
    // 設定ファイルの選択順は MCP と同じ（resolve_secrets_path）。存在の確認だけで、中身は読まない。
    let configured = crate::config::resolve_secrets_path(None).is_file();
    if configured {
        println!("{}", tr("welcome.configured"));
    } else {
        println!(
            "{}",
            tr_with(
                "welcome.setup_next",
                &[("executable", &shell_path(&executable))]
            )
        );
    }
    if (first_run || console_closes_on_exit()) && std::io::stdin().is_terminal() {
        // 初回起動やスタートメニューからの起動のコンソールは、閉じると結果が読めなくなる。確認してから閉じる。
        print!("{}", tr("welcome.press_enter"));
        let _ = std::io::stdout().flush();
        let mut ignored = String::new();
        let _ = std::io::stdin().lock().read_line(&mut ignored);
    }
}

/// 案内に出す MCP 登録の状態の行。CLI を、登録済み・省略（設定か Toolport）・未完了・CLI なしに分ける。
fn registration_lines(
    state: &registration::State,
    mode: McpRegistration,
    executable: &Path,
    log: &str,
    available: impl Fn(&str) -> bool,
) -> Vec<String> {
    // 別の導入先の記録は、今の登録状態ではない。
    let current = registration::saved_spelling(state, executable).is_some();
    let mut groups: [Vec<&str>; 6] = Default::default();
    for tool in connect::SETUP_TOOLS {
        let label = if tool == "claude" {
            "Claude Code"
        } else {
            "Codex"
        };
        let toolport = state
            .skipped
            .get(tool)
            .is_some_and(|reason| reason.starts_with("toolport"));
        let group = if current && state.disabled.contains(tool) {
            5
        } else if current && state.done.contains(tool) {
            0
        } else if mode == McpRegistration::Off {
            1
        } else if current && toolport && mode == McpRegistration::Auto {
            2
        } else if available(tool) {
            3
        } else {
            4
        };
        groups[group].push(label);
    }
    let [registered, off, toolport, incomplete, no_cli, disabled] =
        groups.map(|names| names.join(", "));
    [
        (
            !registered.is_empty(),
            tr_with("welcome.registered", &[("clients", &registered)]),
        ),
        (
            !disabled.is_empty(),
            tr_with("welcome.registration_disabled", &[("clients", &disabled)]),
        ),
        (
            !off.is_empty(),
            tr_with("welcome.registration_off", &[("clients", &off)]),
        ),
        (
            !toolport.is_empty(),
            tr_with("welcome.registration_toolport", &[("clients", &toolport)]),
        ),
        (
            !incomplete.is_empty(),
            tr_with(
                "welcome.registration_incomplete",
                &[("clients", &incomplete), ("log", log)],
            ),
        ),
        (
            !no_cli.is_empty(),
            tr_with("welcome.registration_no_cli", &[("clients", &no_cli)]),
        ),
    ]
    .into_iter()
    .filter_map(|(shown, line)| shown.then_some(line))
    .collect()
}

/// このプロセスの終了とともにコンソールが閉じるか（コンソールに付いているのが自分だけか）。
/// スタートメニューから起動すると専用のコンソールが作られ、案内を出した直後に閉じてしまうため、
/// そのときも Enter を待つ。ターミナルから起動した場合はシェルも同じコンソールに付いているので待たない。
#[cfg(windows)]
fn console_closes_on_exit() -> bool {
    let mut ids = [0u32; 4];
    // SAFETY: ids は ids.len() 個の u32 を書き込める領域。戻り値は付いているプロセスの数（失敗は 0）。
    let count = unsafe {
        windows_sys::Win32::System::Console::GetConsoleProcessList(
            ids.as_mut_ptr(),
            ids.len() as u32,
        )
    };
    count == 1
}

#[cfg(not(windows))]
fn console_closes_on_exit() -> bool {
    false
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::test_dir::TestDir;

    pub(crate) fn scratch(label: &str) -> TestDir {
        TestDir::new(label)
    }

    #[test]
    fn welcome_reports_only_what_was_actually_registered() {
        let executable = Path::new("plumivox-fixture");
        let state = registration::State {
            executable: Some(executable.display().to_string()),
            done: ["claude".to_string()].into(),
            skipped: [("codex".to_string(), "toolport".to_string())].into(),
            ..Default::default()
        };
        let lines = |state: &registration::State, mode, cli: bool| {
            registration_lines(state, mode, executable, "fixture.log", |_| cli)
        };
        let both = |key: &'static str| tr_with(key, &[("clients", "Claude Code, Codex")]);
        let one = |key: &'static str, client: &str| tr_with(key, &[("clients", client)]);
        assert_eq!(
            lines(&state, McpRegistration::Auto, true),
            [
                one("welcome.registered", "Claude Code"),
                one("welcome.registration_toolport", "Codex")
            ]
        );
        let none = registration::State::default();
        assert_eq!(
            lines(&none, McpRegistration::Off, true),
            [both("welcome.registration_off")]
        );
        assert_eq!(
            lines(&none, McpRegistration::Auto, false),
            [both("welcome.registration_no_cli")]
        );
        // 登録に失敗した（記録が残らない）ものと、direct で残った古い省略理由は未完了。
        let incomplete = |clients: &str| {
            tr_with(
                "welcome.registration_incomplete",
                &[("clients", clients), ("log", "fixture.log")],
            )
        };
        assert_eq!(
            lines(&none, McpRegistration::Auto, true),
            [incomplete("Claude Code, Codex")]
        );
        assert_eq!(
            lines(&state, McpRegistration::Direct, true),
            [
                one("welcome.registered", "Claude Code"),
                incomplete("Codex")
            ]
        );
        // 無効な登録を変えなかった CLI は `done` でも「済み」に含めない。
        let disabled = registration::State {
            done: ["claude".to_string(), "codex".to_string()].into(),
            disabled: ["codex".to_string()].into(),
            skipped: Default::default(),
            ..state.clone()
        };
        assert_eq!(
            lines(&disabled, McpRegistration::Auto, true),
            [
                one("welcome.registered", "Claude Code"),
                one("welcome.registration_disabled", "Codex")
            ]
        );
    }

    #[test]
    fn broken_or_mistyped_json_falls_back_per_field() {
        let default = AutoUpdateSettings::default();
        for broken in [&b""[..], b"{", b"not json", b"[1,2]", b"null", b"\xff\xfe"] {
            assert_eq!(parse_settings(broken), default);
        }
        let parsed =
            parse_settings(br#"{"auto_update":"no","last_checked_at":123,"last_failed_at":"x"}"#);
        assert!(parsed.auto_update);
        assert_eq!(parsed.last_checked_at, Some(123));
        assert_eq!(parsed.last_failed_at, None);
        assert!(!parse_settings(br#"{"auto_update":false}"#).auto_update);
    }

    #[test]
    fn a_leading_bom_does_not_discard_the_settings() {
        let text = b"\xef\xbb\xbf{\"auto_update\":false,\"note\":\"mine\"}";
        assert!(!parse_settings(text).auto_update);
        let dir = scratch("settings-bom");
        fs::write(dir.join(SETTINGS_FILE), text).unwrap();
        record_time(&dir, "last_checked_at", 7).unwrap();
        let value: Value =
            serde_json::from_slice(&fs::read(dir.join(SETTINGS_FILE)).unwrap()).unwrap();
        assert_eq!(value["auto_update"], false);
        assert_eq!(value["note"], "mine");
        assert_eq!(value["last_checked_at"], 7);
    }

    #[test]
    fn mcp_registration_is_an_exact_lowercase_match_and_null_means_unset() {
        let parse = |text: &str| parse_settings(text.as_bytes());
        for (text, mode) in [
            (r#"{"mcp_registration":"direct"}"#, McpRegistration::Direct),
            (r#"{"mcp_registration":"off"}"#, McpRegistration::Off),
            (r#"{"mcp_registration":"auto"}"#, McpRegistration::Auto),
            (r#"{"mcp_registration":null}"#, McpRegistration::Auto),
            (r#"{}"#, McpRegistration::Auto),
        ] {
            let parsed = parse(text);
            assert_eq!(parsed.mcp_registration, mode);
            assert!(!parsed.mcp_registration_invalid, "{text}");
        }
        for text in [
            r#"{"mcp_registration":"OFF"}"#,
            r#"{"mcp_registration":" off"}"#,
            r#"{"mcp_registration":1}"#,
        ] {
            let parsed = parse(text);
            assert_eq!(parsed.mcp_registration, McpRegistration::Auto);
            assert!(parsed.mcp_registration_invalid, "{text}");
        }
    }

    #[test]
    fn recording_keeps_other_keys_and_each_time_separately() {
        let dir = scratch("settings-record");
        fs::write(
            dir.join(SETTINGS_FILE),
            br#"{"auto_update":false,"note":"mine"}"#,
        )
        .unwrap();
        record_time(&dir, "last_checked_at", 1_000).unwrap();
        record_time(&dir, "last_failed_at", 2_000).unwrap();
        let settings = load_settings(&dir);
        assert!(!settings.auto_update);
        assert_eq!(settings.last_checked_at, Some(1_000));
        assert_eq!(settings.last_failed_at, Some(2_000));
        let value: Value =
            serde_json::from_slice(&fs::read(dir.join(SETTINGS_FILE)).unwrap()).unwrap();
        assert_eq!(value["note"], "mine");
        // 一時ファイルを残さない。
        assert_eq!(fs::read_dir(&dir).unwrap().count(), 1);
        // 壊れたファイルは作り直す。
        fs::write(dir.join(SETTINGS_FILE), b"{ broken").unwrap();
        record_time(&dir, "last_checked_at", 5).unwrap();
        assert_eq!(load_settings(&dir).last_checked_at, Some(5));
    }

    #[cfg(windows)]
    #[test]
    fn settings_that_cannot_be_read_are_not_overwritten() {
        use std::os::windows::fs::OpenOptionsExt;
        let dir = scratch("settings-unreadable");
        let path = dir.join(SETTINGS_FILE);
        fs::write(&path, br#"{"auto_update":false}"#).unwrap();
        // 読み取りは拒み、置き換えは許して開く（FILE_SHARE_DELETE）。
        let held = fs::OpenOptions::new()
            .read(true)
            .share_mode(4)
            .open(&path)
            .unwrap();
        let recorded = record_time(&dir, "last_checked_at", 7);
        drop(held);
        assert!(recorded.is_err());
        assert_eq!(fs::read(&path).unwrap(), br#"{"auto_update":false}"#);
    }

    #[test]
    fn a_future_time_is_due_so_a_rewound_clock_never_stops_checks() {
        // 時計の巻き戻しや手編集で時刻が未来になっても、永久に確認しない状態にならない（固有の契約）。
        assert!(is_due(Some(5_000), 1_000));
        // 失敗が新しければ、成功が古くても確認しない（失敗の連打を避ける）。
        let day = CHECK_INTERVAL.as_secs();
        let now = 1_000_000;
        let failed_recently = AutoUpdateSettings {
            last_checked_at: Some(now - day),
            last_failed_at: Some(now - 60),
            ..AutoUpdateSettings::default()
        };
        assert!(!should_check(&failed_recently, now));
    }

    #[test]
    fn a_process_started_during_verification_keeps_the_update_pending() {
        let mut calls = 0;
        let blocker = apply_blocker(
            || {
                calls += 1;
                Ok(if calls == 1 { Vec::new() } else { vec![42] })
            },
            || Ok(None),
        )
        .unwrap();
        assert_eq!(blocker, Some(ApplyOutcome::Busy(vec![42])));
        // 最初から動いていれば、検証もしない。
        let blocker = apply_blocker(|| Ok(vec![7]), || panic!("verified while busy")).unwrap();
        assert_eq!(blocker, Some(ApplyOutcome::Busy(vec![7])));
    }

    #[test]
    fn a_refused_download_leaves_nothing_and_deltas_are_not_offered() {
        /// 署名の無い取得物を置き、full と delta の2件を返す更新元。
        struct Unsigned;
        impl UpdateSource for Unsigned {
            fn get_release_feed(
                &self,
                _: &str,
                _: &velopack::bundle::Manifest,
                _: &str,
            ) -> std::result::Result<VelopackAssetFeed, velopack::Error> {
                let asset = |kind: &str| VelopackAsset {
                    Type: kind.into(),
                    ..Default::default()
                };
                Ok(VelopackAssetFeed {
                    Assets: vec![asset("Full"), asset("Delta")],
                })
            }
            fn download_release_entry(
                &self,
                _: &VelopackAsset,
                local_file: &Path,
                _: Option<std::sync::mpsc::Sender<i16>>,
            ) -> std::result::Result<(), velopack::Error> {
                fs::write(local_file, b"not a signed package")?;
                Ok(())
            }
        }
        let dir = scratch("verified-source");
        let file = dir.join("app.partial");
        let source = VerifiedSource(Box::new(Unsigned));
        let result = source.download_release_entry(&VelopackAsset::default(), &file, None);
        assert!(result.is_err());
        assert!(!file.exists(), "the refused download was left behind");
        let feed = source
            .get_release_feed("win", &Default::default(), "")
            .unwrap();
        assert_eq!(feed.Assets.len(), 1);
        assert_eq!(feed.Assets[0].Type, "Full");
    }

    #[test]
    fn only_a_package_that_fails_verification_is_discarded() {
        let dir = scratch("discard-package");
        let package = dir.join("a.nupkg");
        fs::write(&package, b"x").unwrap();
        discard_broken_package(&dir, "a.nupkg", |_| Ok(())).unwrap();
        assert!(package.is_file());
        discard_broken_package(&dir, "a.nupkg", |_| Err("broken".into())).unwrap();
        assert!(!package.exists());
        // 無ければ何もしない。単一のファイル名と通常のファイル以外は失敗にする。
        discard_broken_package(&dir, "a.nupkg", |_| panic!("verified nothing")).unwrap();
        fs::create_dir(dir.join("folder.nupkg")).unwrap();
        for name in [
            "folder.nupkg",
            "..",
            "",
            "sub/a.nupkg",
            r"sub\a.nupkg",
            "C:a",
        ] {
            assert!(
                discard_broken_package(&dir, name, |_| Err("broken".into())).is_err(),
                "{name}"
            );
        }
    }

    #[test]
    fn lock_is_exclusive_between_holders() {
        let dir = scratch("lock");
        let first = try_lock_named(&dir, LOCK_FILE).expect("first holder");
        assert!(
            try_lock_named(&dir, LOCK_FILE).is_none(),
            "second holder must not run"
        );
        drop(first);
        assert!(try_lock_named(&dir, LOCK_FILE).is_some());
    }

    #[test]
    fn waiting_for_a_lock_gives_up_at_the_limit_and_gets_a_released_one() {
        let dir = scratch("lock-wait");
        let first = try_lock_named(&dir, LOCK_FILE).expect("first holder");
        assert!(wait_lock_named(&dir, LOCK_FILE, Duration::from_millis(120)).is_none());
        let releaser = std::thread::spawn(move || {
            std::thread::sleep(Duration::from_millis(150));
            drop(first);
        });
        assert!(wait_lock_named(&dir, LOCK_FILE, Duration::from_secs(30)).is_some());
        releaser.join().unwrap();
    }

    #[test]
    fn unmanaged_builds_do_nothing() {
        // テストの実行ファイルは Velopack の導入先ではない。状態フォルダーにも触れずに戻る。
        assert!(locate().is_none());
        assert!(!is_managed());
        assert_eq!(update_apply().unwrap(), ApplyOutcome::Unmanaged);
        assert_eq!(
            uninstall_setup(&["--apply".into()]).unwrap()["status"],
            "unmanaged"
        );
        assert!(uninstall_setup(&["--force".into()]).is_err());
        spawn_background();
    }

    #[cfg(unix)]
    #[test]
    fn state_folder_is_created_private() {
        use std::os::unix::fs::MetadataExt;
        let base = scratch("state-private");
        let dir = base.join(STATE_DIR_NAME);
        assert!(create_private_dir(&dir, "update state").unwrap());
        assert_eq!(fs::metadata(&dir).unwrap().mode() & 0o777, 0o700);
        // 既存のフォルダーはそのまま使う。
        assert!(!create_private_dir(&dir, "update state").unwrap());
    }
}
