//! 取得した更新パッケージの検証（取得の直後と、適用の直前の2回行う）。
//!
//! 名前の一覧と中身は、Velopack が展開に使うのと同じ `velopack::bundle` で読み、展開先や選ばれるファイルが
//! 検査と食い違う名前を拒否する。manifest（nuspec・sq.version）の mainExe も期待値と照合する。
//!
//! R2 からの HTTPS と Velopack のフィードのハッシュは、配信元の改ざんと転送の破損を防ぐが、
//! 「配信元に誰かが別のビルドを置いた」場合は防げない。そこで Windows では、適用前にパッケージ内の
//! 全ての PE（.exe・.dll）を取り出し、Authenticode の署名が有効で、署名者の CN が期待どおり
//! （本人の Certum 証明書）であることを確かめる。満たさなければ適用しない。
//!
//! 主実行ファイル（`lib/app/plumivox.exe`）だけでなく全ての PE を検査するのは、後で実行される Update.exe
//! （パッケージ内では `Squirrel.exe`）を差し替えられると、主実行ファイルの署名だけでは防げないため。
//! 主実行ファイルと Squirrel.exe は、ちょうど1つずつあることも確かめる。
//!
//! 限界（意図して範囲を絞っている）:
//! - 検査から適用までの間に利用者権限で nupkg を差し替えられる競合は防げない（同じ権限なら導入先の
//!   実行ファイルそのものも書き換えられるため、この検査の脅威モデルの外）。
//! - 失効確認（OCSP/CRL）は行わない（ログオン時にネットワークが無くても適用できるようにするため）。
//!
//! macOS では、UpdateMac が導入先へ展開するのと同じ関数（velopack の `extract_lib_contents_to_path`）で
//! nupkg を私的な一時フォルダーへ展開し、その .app を `codesign --verify --deep --strict` と、
//! 「Apple が発行した Developer ID Application 証明書で、チーム ID が本人のもの」という要件で検証し、
//! 公証を `spctl` で確かめる（Remnifold の実機検証済みの手順と同じ。Plumivox の macOS 梱包は未実施）。
type Result<T> = super::Result<T>;
use std::path::Path;

/// 期待する署名者の CN（本人の共通のコード署名証明書。thumbprint は年次更新で変わるため CN で照合する）。
#[cfg_attr(not(windows), allow(dead_code))]
pub const EXPECTED_SIGNER_COMMON_NAME: &str = "Open Source Developer Yuichiro Shinozaki";
/// パッケージ内の主実行ファイルのパス（Velopack の nupkg は `lib/app/` 配下に導入物を持つ）。
#[cfg_attr(not(windows), allow(dead_code))]
const MAIN_EXE_ENTRY: &str = "lib/app/plumivox.exe";
/// Velopack の Update.exe の、パッケージ内での名前。
#[cfg_attr(not(windows), allow(dead_code))]
const UPDATER_ENTRY: &str = "lib/app/Squirrel.exe";
/// 期待する Apple Developer のチーム ID（Developer ID Application 証明書の OU）。公開情報で秘密ではない。
#[cfg_attr(not(target_os = "macos"), allow(dead_code))]
pub const EXPECTED_TEAM_ID: &str = "SL228Y8UUR";
/// macOS のパッケージ内の主実行ファイル（nupkg の `lib/app/` が .app の中身そのもの）。
#[cfg_attr(not(target_os = "macos"), allow(dead_code))]
const MAC_MAIN_EXE_ENTRY: &str = "lib/app/Contents/MacOS/plumivox";
/// macOS の更新器（UpdateMac）の、パッケージ内での名前。
#[cfg_attr(not(target_os = "macos"), allow(dead_code))]
const MAC_UPDATER_ENTRY: &str = "lib/app/Contents/MacOS/UpdateMac";

/// Velopack が導入先の直下の起動用に書き出す stub の、パッケージ内での名前。vpk は題名（`--packTitle`）から
/// 名付けるので、本番とテスト用梱包の題名の分だけを許す（xtask の `pack` の題名と一致させる）。
#[cfg_attr(not(windows), allow(dead_code))]
const STUB_ENTRIES: [&str; 2] = [
    "lib/app/Plumivox_ExecutionStub.exe",
    "lib/app/Plumivox Velopack Test_ExecutionStub.exe",
];
/// manifest の mainExe の期待値（適用後に Velopack が起動する実行ファイル）。
#[cfg_attr(not(any(windows, target_os = "macos")), allow(dead_code))]
const EXPECTED_MAIN_EXE: &str = if cfg!(windows) {
    "plumivox.exe"
} else {
    "plumivox"
};

/// 署名の検証を省いてよいか。テスト用の feature を付けたビルドで、環境変数が明示されたときだけ真。
/// 本番ビルドでは常に偽で、この分岐自体がコンパイルされない。
fn unsigned_allowed_for_test() -> bool {
    #[cfg(feature = "update-feed-test")]
    {
        std::env::var_os("PLUMIVOX_UPDATE_ALLOW_UNSIGNED").is_some_and(|value| value == "1")
    }
    #[cfg(not(feature = "update-feed-test"))]
    {
        false
    }
}

/// nupkg の中身を検証する。通れば Ok、満たさなければ理由つきの Err（理由は診断・標準出力へ出してよい短文）。
pub fn verify_package(package: &Path) -> Result<()> {
    // テスト用の許可が省くのは署名の検証だけ（名前と manifest の検査は常に行う）。
    #[cfg(windows)]
    {
        let signer = (!unsigned_allowed_for_test()).then_some(EXPECTED_SIGNER_COMMON_NAME);
        windows::verify_package(package, signer)
    }
    #[cfg(target_os = "macos")]
    {
        let team = (!unsigned_allowed_for_test()).then_some(EXPECTED_TEAM_ID);
        macos::verify_package(package, team)
    }
    #[cfg(not(any(windows, target_os = "macos")))]
    {
        let _ = package;
        Err("Updates are not supported on this OS.".into())
    }
}

/// 曖昧な名前を含むか。区切りの `\` とドライブの `:` に加えて、要素ごとに、空（絶対パス・重なった `/`。
/// ディレクトリ項目の末尾の `/` だけは許す）、末尾が `.` か空白（`.`・`..` を含む）、制御文字を調べる。
/// `~`（NTFS の 8.3 短縮名。`SQ8B64~1.VER` は `sq.version` を上書きする）と ASCII 以外（正規化で別の名前と
/// 同じになりうる）も拒否する。
/// 正規のパッケージには現れない。
#[cfg_attr(not(any(windows, target_os = "macos")), allow(dead_code))]
fn ambiguous(name: &str) -> bool {
    let last = name.split('/').count() - 1;
    name.contains(['\\', ':', '~'])
        || !name.is_ascii()
        || name.split('/').enumerate().any(|(index, part)| {
            (part.is_empty() && (index != last || last == 0))
                || part.ends_with(['.', ' '])
                || part.chars().any(char::is_control)
        })
}

/// Velopack の展開は、固定されていない正規表現 `lib[\\/][^\\/]*[\\/]` の最初の一致を取り除いた名前へ書き出す。
/// 一致が先頭の `lib/app/` 以外にあると、検査が見る名前と書き出し先が食い違う。
#[cfg_attr(not(any(windows, target_os = "macos")), allow(dead_code))]
fn misplaced_lib(name: &str) -> bool {
    name.match_indices("lib/").any(|(index, found)| {
        name[index + found.len()..].contains('/') && !(index == 0 && name.starts_with("lib/app/"))
    })
}

/// Velopack が nuspec として読むのは、名前が `.nuspec` で終わる最初の項目。ルートの1件だけを許す。
#[cfg_attr(not(any(windows, target_os = "macos")), allow(dead_code))]
fn root_nuspec(name: &str) -> bool {
    !name.contains('/') && name.ends_with(".nuspec")
}

/// macOS の nupkg の名前を確かめる。曖昧な名前はパッケージごと拒否し、主実行ファイルと UpdateMac が
/// 大小を無視してちょうど1つずつあることを要求する。戻り値は展開後の合計サイズ（zip 爆弾の検出に使う）。
#[cfg_attr(not(target_os = "macos"), allow(dead_code))]
fn mac_package_names(entries: &[(String, u64)]) -> Result<u64> {
    let (mut main, mut updater, mut nuspec, mut total) = (0, 0, 0, 0u64);
    for (name, size) in entries {
        let lower = name.to_ascii_lowercase();
        // Velopack は末尾が「任意の1文字＋__symlink」の項目をリンクにする。正規の `X.__symlink` だけを通す。
        let bad_link = lower.ends_with("__symlink")
            && !name
                .strip_suffix(".__symlink")
                .is_some_and(|link| !link.ends_with('/') && !ambiguous(link));
        if ambiguous(name)
            || misplaced_lib(name)
            || bad_link
            || (lower.ends_with(".nuspec") && !root_nuspec(name))
        {
            return Err("The update package has an entry name that is not allowed.".into());
        }
        nuspec += usize::from(lower.ends_with(".nuspec"));
        main += usize::from(name.eq_ignore_ascii_case(MAC_MAIN_EXE_ENTRY));
        updater += usize::from(name.eq_ignore_ascii_case(MAC_UPDATER_ENTRY));
        total = total.saturating_add(*size);
    }
    if main != 1 || updater != 1 {
        return Err(
            "The update package must contain exactly one main executable and one updater.".into(),
        );
    }
    if nuspec != 1 {
        return Err("The update package must contain exactly one manifest.".into());
    }
    Ok(total)
}

/// macOS のリンクが展開先の外を指さず、どの項目も別のリンクの配下に置かれないことを確かめる
/// （展開の前に行う）。引数は nupkg の名前と、リンクならその中身。
#[cfg_attr(not(target_os = "macos"), allow(dead_code))]
fn mac_links_are_contained(entries: &[(String, Option<String>)]) -> Result<()> {
    let refused = || "The update package has a link that is not allowed.".to_string();
    let destination = |name: &str| -> Option<String> {
        let path = name.strip_prefix("lib/app/")?.trim_end_matches('/');
        // macOS の既定のファイルシステムは大小を区別しない。
        Some(
            path.strip_suffix(".__symlink")
                .unwrap_or(path)
                .to_lowercase(),
        )
    };
    let links: std::collections::HashSet<String> = entries
        .iter()
        .filter(|(_, target)| target.is_some())
        .filter_map(|(name, _)| destination(name))
        .collect();
    for (name, target) in entries {
        let Some(path) = destination(name) else {
            continue;
        };
        if path
            .match_indices('/')
            .any(|(index, _)| links.contains(&path[..index]))
        {
            return Err(refused());
        }
        let Some(target) = target else {
            continue;
        };
        // Velopack と同じく末尾の / を落とす。`..` は先頭に並ぶものだけを許す（途中の `..` は、
        // 手前のリンクをたどった先から上がるため、字面では行き先が決まらない）。
        let target = target.trim_end_matches('/');
        if target.is_empty() || target.starts_with('/') || target.contains('\0') {
            return Err(refused());
        }
        let mut depth = path.matches('/').count();
        let mut descended = false;
        for part in target.split('/') {
            match part {
                "" | "." => {}
                ".." if !descended && depth > 0 => depth -= 1,
                ".." => return Err(refused()),
                _ => descended = true,
            }
        }
    }
    Ok(())
}

/// manifest の mainExe が期待値かを確かめる。読み方は Velopack と同じ。
#[cfg_attr(not(any(windows, target_os = "macos")), allow(dead_code))]
fn check_manifest(xml: &str, expected: &str) -> Result<()> {
    let manifest = velopack::bundle::read_manifest_from_string(xml)
        .map_err(|_| "The update package manifest could not be read.".to_string())?;
    if manifest.main_exe != expected {
        return Err("The update package manifest names an unexpected main executable.".into());
    }
    Ok(())
}

/// 名前を確かめ終える前の、開いたパッケージ。名前と中身は Velopack の読み方を使う。
#[cfg(any(windows, target_os = "macos"))]
struct Package {
    bundle: velopack::bundle::BundleZip<'static>,
    // 展開サイズの上限を確かめるための、同じファイルの別の読み手。
    archive: zip::ZipArchive<std::fs::File>,
    names: Vec<String>,
    #[cfg_attr(not(target_os = "macos"), allow(dead_code))]
    sizes: Vec<u64>,
}

/// 検査のために取り出した一時ファイル。必ず消す。
#[cfg(any(windows, target_os = "macos"))]
struct Temporary(std::path::PathBuf);

#[cfg(any(windows, target_os = "macos"))]
impl Drop for Temporary {
    fn drop(&mut self) {
        let _ = std::fs::remove_file(&self.0);
    }
}

#[cfg(any(windows, target_os = "macos"))]
impl Package {
    fn open(path: &Path) -> Result<Self> {
        let unreadable = || "The update package is not a readable archive.".to_string();
        let file = std::fs::File::open(path)
            .map_err(|_| "The update package could not be opened.".to_string())?;
        let mut archive = zip::ZipArchive::new(file).map_err(|_| unreadable())?;
        let mut names = Vec::with_capacity(archive.len());
        let mut sizes = Vec::with_capacity(archive.len());
        for index in 0..archive.len() {
            let entry = archive.by_index_raw(index).map_err(|_| unreadable())?;
            names.push(entry.name().map_err(|_| unreadable())?.into_owned());
            sizes.push(entry.size());
        }
        let bundle = velopack::bundle::load_bundle_from_file(path).map_err(|_| unreadable())?;
        if bundle.get_file_names().map_err(|_| unreadable())? != names {
            return Err("The update package is read differently by the updater.".into());
        }
        Ok(Self {
            bundle,
            archive,
            names,
            sizes,
        })
    }

    /// 上限を確かめてから、Velopack が書き出すのと同じ内容を一時ファイルへ取り出す。
    fn extract(&mut self, index: usize, limit: u64) -> Result<Temporary> {
        use std::io::Read;
        let unreadable = || "The update package is not a readable archive.".to_string();
        let mut entry = self.archive.by_index(index).map_err(|_| unreadable())?;
        let size = std::io::copy(&mut entry.by_ref().take(limit + 1), &mut std::io::sink())
            .map_err(|_| unreadable())?;
        if size > limit {
            return Err("A file in the update package is too large.".into());
        }
        drop(entry);
        let temporary = Temporary(
            std::env::temp_dir().join(format!("plumivox-update-verify-{}.bin", random_suffix())),
        );
        self.bundle
            .extract_zip_idx_to_path(index, &temporary.0)
            .map_err(|_| unreadable())?;
        Ok(temporary)
    }

    fn text(&mut self, index: usize) -> Result<String> {
        let file = self.extract(index, 1024 * 1024)?;
        std::fs::read_to_string(&file.0)
            .map_err(|_| "A file in the update package could not be read.".to_string())
    }

    /// nuspec と、導入先へ書き出されて以後の manifest になる sq.version の両方を照合する。
    fn check_manifests(&mut self) -> Result<()> {
        for index in 0..self.names.len() {
            let name = &self.names[index];
            let last = name.rsplit('/').next().unwrap_or_default();
            if name.ends_with(".nuspec") || last.eq_ignore_ascii_case("sq.version") {
                check_manifest(&self.text(index)?, EXPECTED_MAIN_EXE)?;
            }
        }
        Ok(())
    }
}

/// codesign に渡す要件。Apple のルートに連なり（anchor apple generic）、中間が Developer ID の CA
/// （1.2.840.113635.100.6.2.6）、葉が Developer ID Application（1.2.840.113635.100.6.1.13）で、
/// 葉の OU（チーム ID）が期待どおりであること。自己署名の証明書に同じ OU を書いても通らない。
/// codesign には `-R=<要件>` の1引数で渡す（Remnifold の実機で確認済みの形）。
#[cfg_attr(not(target_os = "macos"), allow(dead_code))]
pub fn developer_id_requirement(team_id: &str) -> String {
    format!(
        "anchor apple generic and certificate 1[field.1.2.840.113635.100.6.2.6] exists and certificate leaf[field.1.2.840.113635.100.6.1.13] exists and certificate leaf[subject.OU] = \"{team_id}\""
    )
}

/// 一時ファイル・フォルダーの名前に使う乱数の接尾辞。
#[cfg_attr(not(any(windows, target_os = "macos")), allow(dead_code))]
fn random_suffix() -> String {
    format!("{}-{:016x}", std::process::id(), rand::random::<u64>())
}

#[cfg(target_os = "macos")]
mod macos {
    use super::*;
    use std::{os::unix::fs::DirBuilderExt, path::PathBuf, process::Command};

    /// 展開後の合計サイズの上限（Plumivox の .app は数十 MB。これを大きく超えるものは異常として拒否する）。
    const MAX_EXTRACTED: u64 = 1024 * 1024 * 1024;

    /// `team_id` が無いのはテスト用の許可があるときだけで、署名の検証を省く。
    pub fn verify_package(package: &Path, team_id: Option<&str>) -> Result<()> {
        // 名前・サイズ・manifest・リンクを先に確かめる（展開前に拒否する）。
        let mut content = Package::open(package)?;
        let entries: Vec<(String, u64)> = content
            .names
            .iter()
            .cloned()
            .zip(content.sizes.iter().copied())
            .collect();
        if mac_package_names(&entries)? > MAX_EXTRACTED {
            return Err("The update package is too large.".into());
        }
        content.check_manifests()?;
        let mut links = Vec::with_capacity(content.names.len());
        for index in 0..content.names.len() {
            let name = content.names[index].clone();
            let target = if name.ends_with(".__symlink") {
                Some(content.text(index)?)
            } else {
                None
            };
            links.push((name, target));
        }
        mac_links_are_contained(&links)?;
        let Some(team_id) = team_id else {
            return Ok(());
        };
        // 検査は私的な一時フォルダー（0700）で行い、結果にかかわらず消す。
        let work = std::env::temp_dir().join(format!("plumivox-update-verify-{}", random_suffix()));
        std::fs::DirBuilder::new()
            .mode(0o700)
            .create(&work)
            .map_err(|_| "A private verification folder could not be created.".to_string())?;
        let result = verify_in(package, &work, team_id);
        let _ = std::fs::remove_dir_all(&work);
        result
    }

    fn verify_in(package: &Path, work: &Path, team_id: &str) -> Result<()> {
        // .app としての名前で展開する（codesign はバンドルとして扱う）。展開は UpdateMac と同じ関数で行い、
        // 実際に導入先へ入れ替わる中身を検証する。
        let app: PathBuf = work.join("Plumivox.app");
        let bundle = velopack::bundle::load_bundle_from_file(package)
            .map_err(|_| "The update package is not a readable Velopack package.".to_string())?;
        bundle
            .extract_lib_contents_to_path(&app, |_| {})
            .map_err(|_| {
                "The update package could not be extracted for verification.".to_string()
            })?;
        verify_app(&app, team_id)
    }

    /// .app の署名が、バンドル全体で有効かつ期待の Developer ID のものであることを確かめる。
    pub fn verify_app(app: &Path, team_id: &str) -> Result<()> {
        let status = Command::new("/usr/bin/codesign")
            .arg("--verify")
            .arg("--deep")
            .arg("--strict")
            .arg(format!("-R={}", developer_id_requirement(team_id)))
            .arg(app)
            .stdin(std::process::Stdio::null())
            .stdout(std::process::Stdio::null())
            .stderr(std::process::Stdio::null())
            .status()
            .map_err(|_| "codesign could not be started.".to_string())?;
        if !status.success() {
            return Err("The update package is not signed by the expected Developer ID.".into());
        }
        if !notarized(app) {
            return Err("The update package is not notarized.".into());
        }
        Ok(())
    }

    /// 公証の確認。利用者が Gatekeeper の判定自体を切っている（`spctl --status` が disabled）場合は省く
    /// （利用者が公証の保証を自ら外しているため。Developer ID の署名の確認は常に行う）。
    fn notarized(app: &Path) -> bool {
        let assessed = Command::new("/usr/sbin/spctl")
            .args(["--assess", "--type", "execute", "-vv"])
            .arg(app)
            .stdin(std::process::Stdio::null())
            .output();
        if let Ok(output) = assessed {
            let text = format!(
                "{}{}",
                String::from_utf8_lossy(&output.stdout),
                String::from_utf8_lossy(&output.stderr)
            );
            if output.status.success() && text.contains("source=Notarized Developer ID") {
                return true;
            }
        }
        Command::new("/usr/sbin/spctl")
            .arg("--status")
            .stdin(std::process::Stdio::null())
            .output()
            .is_ok_and(|output| {
                String::from_utf8_lossy(&output.stdout).contains("assessments disabled")
            })
    }
}

/// nupkg（zip）の中の名前が、書き出し先で曖昧にならないかを確かめ、署名を検査すべき PE（.exe・.dll）の
/// 位置を返す。主実行ファイルと Update.exe は、大小を無視してちょうど1つずつあること。
#[cfg_attr(not(windows), allow(dead_code))]
fn package_pe_entries(names: &[String]) -> Result<Vec<usize>> {
    let (mut main, mut updater, mut nuspec) = (0, 0, 0);
    let mut entries = Vec::new();
    for (index, name) in names.iter().enumerate() {
        let lower = name.to_ascii_lowercase();
        // Velopack が Update.exe に使うのは、場所を問わず名前が Squirrel.exe で終わる最初の項目。
        let is_updater = lower.ends_with("squirrel.exe");
        // 末尾が「任意の1文字＋__symlink」の項目はリンクになる。`_ExecutionStub.exe` は名前を縮めて
        // 導入先の直下へ書き出されるので、正規の stub だけを通す。
        if ambiguous(name)
            || misplaced_lib(name)
            || lower.ends_with("__symlink")
            || (is_updater && name != UPDATER_ENTRY)
            || (lower.ends_with("_executionstub.exe")
                && !STUB_ENTRIES
                    .iter()
                    .any(|stub| name.eq_ignore_ascii_case(stub)))
            || (lower.ends_with(".nuspec") && !root_nuspec(name))
        {
            return Err("The update package has an entry name that is not allowed.".into());
        }
        if lower.ends_with(".exe") || lower.ends_with(".dll") {
            entries.push(index);
        }
        main += usize::from(name.eq_ignore_ascii_case(MAIN_EXE_ENTRY));
        updater += usize::from(is_updater);
        nuspec += usize::from(lower.ends_with(".nuspec"));
    }
    if main != 1 || updater != 1 {
        return Err(
            "The update package must contain exactly one main executable and one updater.".into(),
        );
    }
    if nuspec != 1 {
        return Err("The update package must contain exactly one manifest.".into());
    }
    Ok(entries)
}

#[cfg(windows)]
pub(crate) mod windows {
    use super::*;
    use std::{
        ffi::c_void,
        os::windows::ffi::OsStrExt,
        ptr::{null, null_mut},
    };
    use windows_sys::{
        Win32::{
            Foundation::INVALID_HANDLE_VALUE,
            Security::{
                Cryptography::{
                    CERT_CONTEXT, CERT_FIND_SUBJECT_CERT, CERT_INFO, CERT_NAME_ATTR_TYPE,
                    CERT_QUERY_CONTENT_FLAG_PKCS7_SIGNED_EMBED, CERT_QUERY_FORMAT_FLAG_BINARY,
                    CERT_QUERY_OBJECT_FILE, CMSG_SIGNER_CERT_INFO_PARAM, CertCloseStore,
                    CertFindCertificateInStore, CertFreeCertificateContext, CertGetNameStringW,
                    CryptMsgClose, CryptMsgGetParam, CryptQueryObject, PKCS_7_ASN_ENCODING,
                    X509_ASN_ENCODING, szOID_COMMON_NAME,
                },
                WinTrust::{
                    WINTRUST_DATA, WINTRUST_FILE_INFO, WTD_CHOICE_FILE, WTD_REVOKE_NONE,
                    WTD_STATEACTION_CLOSE, WTD_STATEACTION_VERIFY, WTD_UI_NONE, WinVerifyTrust,
                },
            },
        },
        core::GUID,
    };

    /// WINTRUST_ACTION_GENERIC_VERIFY_V2 {00AAC56B-CD44-11d0-8CC2-00C04FC295EE}。
    const GENERIC_VERIFY_V2: GUID = GUID {
        data1: 0x00AA_C56B,
        data2: 0xCD44,
        data3: 0x11D0,
        data4: [0x8C, 0xC2, 0x00, 0xC0, 0x4F, 0xC2, 0x95, 0xEE],
    };
    /// 1つの PE の展開サイズの上限（zip 爆弾で一時領域を使い切られないため）。
    const MAX_ENTRY: u64 = 512 * 1024 * 1024;

    /// `expected_common_name` が無いのはテスト用の許可があるときだけで、署名の検証を省く。
    pub fn verify_package(package: &Path, expected_common_name: Option<&str>) -> Result<()> {
        let mut content = Package::open(package)?;
        let entries = package_pe_entries(&content.names)?;
        content.check_manifests()?;
        let Some(expected_common_name) = expected_common_name else {
            return Ok(());
        };
        // 検査する実体は、検査のために取り出した一時ファイル。
        for index in entries {
            let temporary = content.extract(index, MAX_ENTRY)?;
            verify_file(&temporary.0, expected_common_name)?;
        }
        Ok(())
    }

    /// ファイルの Authenticode 署名が有効で、署名者の CN が期待と一致することを確かめる。
    pub fn verify_file(path: &Path, expected_common_name: &str) -> Result<()> {
        if !signature_is_valid(path) {
            return Err(
                "An executable in the update package has no valid Authenticode signature.".into(),
            );
        }
        let actual = signer_common_name(path)
            .ok_or_else(|| "The signer of the update package could not be read.".to_string())?;
        if actual != expected_common_name {
            return Err("The update package is signed by an unexpected publisher.".into());
        }
        Ok(())
    }

    fn wide(path: &Path) -> Vec<u16> {
        path.as_os_str().encode_wide().chain(Some(0)).collect()
    }

    fn signature_is_valid(path: &Path) -> bool {
        let path = wide(path);
        let mut file = WINTRUST_FILE_INFO {
            cbStruct: std::mem::size_of::<WINTRUST_FILE_INFO>() as u32,
            pcwszFilePath: path.as_ptr(),
            hFile: null_mut(),
            pgKnownSubject: null_mut(),
        };
        // SAFETY: ゼロ初期化した構造体に必要な項目を設定してから渡す。state は VERIFY の後に CLOSE で解放する。
        unsafe {
            let mut data: WINTRUST_DATA = std::mem::zeroed();
            data.cbStruct = std::mem::size_of::<WINTRUST_DATA>() as u32;
            data.dwUIChoice = WTD_UI_NONE;
            data.fdwRevocationChecks = WTD_REVOKE_NONE;
            data.dwUnionChoice = WTD_CHOICE_FILE;
            data.Anonymous.pFile = &mut file;
            data.dwStateAction = WTD_STATEACTION_VERIFY;
            let mut action = GENERIC_VERIFY_V2;
            let status = WinVerifyTrust(
                INVALID_HANDLE_VALUE,
                &mut action,
                &mut data as *mut WINTRUST_DATA as *mut c_void,
            );
            data.dwStateAction = WTD_STATEACTION_CLOSE;
            WinVerifyTrust(
                INVALID_HANDLE_VALUE,
                &mut action,
                &mut data as *mut WINTRUST_DATA as *mut c_void,
            );
            status == 0
        }
    }

    /// 埋め込み署名の最初の署名者の証明書から、CN を読む（CryptQueryObject の定番の手順）。
    fn signer_common_name(path: &Path) -> Option<String> {
        let path = wide(path);
        let mut store = null_mut();
        let mut message: *mut c_void = null_mut();
        // SAFETY: 出力はいずれも自分の変数。得たハンドル・コンテキストは末尾で必ず解放する。
        unsafe {
            if CryptQueryObject(
                CERT_QUERY_OBJECT_FILE,
                path.as_ptr() as *const c_void,
                CERT_QUERY_CONTENT_FLAG_PKCS7_SIGNED_EMBED,
                CERT_QUERY_FORMAT_FLAG_BINARY,
                0,
                null_mut(),
                null_mut(),
                null_mut(),
                &mut store,
                &mut message,
                null_mut(),
            ) == 0
            {
                return None;
            }
            let name = (|| {
                let mut size = 0u32;
                if CryptMsgGetParam(
                    message,
                    CMSG_SIGNER_CERT_INFO_PARAM,
                    0,
                    null_mut(),
                    &mut size,
                ) == 0
                {
                    return None;
                }
                // CERT_INFO を指すポインタを含むため、8 バイト境界の領域に取る。
                let mut buffer = vec![0u64; (size as usize).div_ceil(8)];
                if CryptMsgGetParam(
                    message,
                    CMSG_SIGNER_CERT_INFO_PARAM,
                    0,
                    buffer.as_mut_ptr() as *mut c_void,
                    &mut size,
                ) == 0
                {
                    return None;
                }
                let info = buffer.as_ptr() as *const CERT_INFO;
                let certificate: *mut CERT_CONTEXT = CertFindCertificateInStore(
                    store,
                    X509_ASN_ENCODING | PKCS_7_ASN_ENCODING,
                    0,
                    CERT_FIND_SUBJECT_CERT,
                    info as *const c_void,
                    null(),
                );
                if certificate.is_null() {
                    return None;
                }
                let length = CertGetNameStringW(
                    certificate,
                    CERT_NAME_ATTR_TYPE,
                    0,
                    szOID_COMMON_NAME as *const c_void,
                    null_mut(),
                    0,
                );
                let mut text = vec![0u16; length as usize];
                let written = CertGetNameStringW(
                    certificate,
                    CERT_NAME_ATTR_TYPE,
                    0,
                    szOID_COMMON_NAME as *const c_void,
                    text.as_mut_ptr(),
                    length,
                );
                CertFreeCertificateContext(certificate);
                if written <= 1 {
                    return None;
                }
                Some(String::from_utf16_lossy(&text[..written as usize - 1]))
            })();
            CertCloseStore(store, 0);
            CryptMsgClose(message);
            name
        }
    }

    #[cfg(test)]
    mod tests {
        use super::*;

        #[test]
        fn unsigned_executable_is_rejected() {
            // このテスト実行ファイル自身は未署名。
            let me = std::env::current_exe().unwrap();
            assert!(verify_file(&me, EXPECTED_SIGNER_COMMON_NAME).is_err());
        }

        /// 未署名の PE を含む nupkg は、形が正しくても拒否される（署名の検査まで進むことの確認）。
        #[test]
        fn package_with_unsigned_executables_is_rejected() {
            let me = std::fs::read(std::env::current_exe().unwrap()).unwrap();
            let nuspec = manifest("plumivox.exe");
            let package = fixture(
                "trust-nupkg",
                &[
                    ("a.nuspec", nuspec.as_bytes()),
                    ("lib/app/plumivox.exe", &me),
                    ("lib/app/Squirrel.exe", &me),
                ],
            );
            let cn = Some(EXPECTED_SIGNER_COMMON_NAME);
            let error = verify_package(&package.1, cn).unwrap_err();
            assert!(error.contains("Authenticode"), "{error}");
        }

        fn manifest(main_exe: &str) -> String {
            format!(
                "<package><metadata><id>TestApp</id><version>1.0.0</version><mainExe>{main_exe}</mainExe></metadata></package>"
            )
        }

        fn fixture(
            label: &str,
            entries: &[(&str, &[u8])],
        ) -> (crate::test_dir::TestDir, std::path::PathBuf) {
            use std::io::Write;
            use zip::write::SimpleFileOptions;
            let dir = crate::app_update::tests::scratch(label);
            let package = dir.join("TestApp-1.0.0-full.nupkg");
            let mut writer = zip::ZipWriter::new(std::fs::File::create(&package).unwrap());
            for (name, content) in entries {
                writer
                    .start_file(*name, SimpleFileOptions::default())
                    .unwrap();
                writer.write_all(content).unwrap();
            }
            writer.finish().unwrap();
            (dir, package)
        }

        /// 署名の検証を省く場合でも、manifest の mainExe は照合する。
        #[test]
        fn a_manifest_naming_another_main_executable_is_rejected() {
            let good = manifest("plumivox.exe");
            let bad = manifest("other.exe");
            let verify = |label: &str, extra: &[(&str, &[u8])]| {
                let mut entries: Vec<(&str, &[u8])> = vec![
                    ("lib/app/plumivox.exe", b"x"),
                    ("lib/app/Squirrel.exe", b"x"),
                ];
                entries.extend_from_slice(extra);
                let package = fixture(label, &entries);
                verify_package(&package.1, None)
            };
            let sq = "lib/app/sq.version";
            verify("manifest-good", &[("a.nuspec", good.as_bytes())]).unwrap();
            verify(
                "manifest-sq-good",
                &[("a.nuspec", good.as_bytes()), (sq, good.as_bytes())],
            )
            .unwrap();
            for (label, extra) in [
                ("manifest-other", vec![("a.nuspec", bad.as_bytes())]),
                ("manifest-broken", vec![("a.nuspec", &b"<package>"[..])]),
                ("manifest-missing", Vec::new()),
                (
                    "manifest-two",
                    vec![("a.nuspec", good.as_bytes()), ("b.nuspec", bad.as_bytes())],
                ),
                (
                    "manifest-sq",
                    vec![("a.nuspec", good.as_bytes()), (sq, bad.as_bytes())],
                ),
            ] {
                assert!(verify(label, &extra).is_err(), "{label}");
            }
        }

        /// 署名済みファイルがある環境で、署名者の CN の取得と照合を確かめる（`--ignored` で実行する）。
        /// `PLUMIVOX_TEST_SIGNED_FILE` と `PLUMIVOX_TEST_SIGNED_CN` の両方が要る。
        #[test]
        #[ignore = "needs a signed file in PLUMIVOX_TEST_SIGNED_FILE and PLUMIVOX_TEST_SIGNED_CN"]
        fn signed_file_probe() {
            let file = std::env::var_os("PLUMIVOX_TEST_SIGNED_FILE")
                .expect("PLUMIVOX_TEST_SIGNED_FILE is not set");
            let cn = std::env::var("PLUMIVOX_TEST_SIGNED_CN")
                .expect("PLUMIVOX_TEST_SIGNED_CN is not set");
            let file = std::path::PathBuf::from(file);
            assert_eq!(signer_common_name(&file).as_deref(), Some(cn.as_str()));
            verify_file(&file, &cn).unwrap();
            assert!(verify_file(&file, "Someone Else").is_err());
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn names(items: &[&str]) -> Vec<String> {
        items.iter().map(|item| item.to_string()).collect()
    }

    #[test]
    fn main_executable_and_updater_must_appear_exactly_once() {
        let base = [
            "a.nuspec",
            "lib/app/Plumivox.EXE",
            "lib/app/Squirrel.exe",
            "lib/app/x.dll",
            "lib/app/README.md",
        ];
        // 検査するのは全ての .exe と .dll（README は対象外）。
        assert_eq!(package_pe_entries(&names(&base)).unwrap(), vec![1, 2, 3]);
        for missing in 0..3 {
            let mut items = base.to_vec();
            items.remove(missing);
            assert!(
                package_pe_entries(&names(&items)).is_err(),
                "{}",
                base[missing]
            );
        }
        let mut duplicated = base.to_vec();
        duplicated.push("LIB/APP/plumivox.exe");
        assert!(package_pe_entries(&names(&duplicated)).is_err());
    }

    #[test]
    fn ambiguous_entry_names_reject_the_whole_package() {
        for bad in [
            "lib/app/..\\x.exe",
            "lib/../plumivox.exe",
            "C:/x.exe",
            "/abs.exe",
            "lib\\app\\plumivox.exe",
            "lib/app//x.exe",
            "lib//app/x",
            "lib/app/./x",
            "lib/app/.",
            "lib/app/..",
            "lib/app/x.exe.",
            "lib/app/x.exe ",
            "lib/app. /x",
            "lib/app /x",
            "lib/app/x\n",
            "lib/app/x\0y",
            "",
            "lib/app/dir//",
            // Windows の展開は __symlink で終わる項目をリンクとして作るため、Windows では拒否する。
            "lib/app/link.__symlink",
            "lib/app/link.__SYMLINK",
            "lib/app/dir__symlink",
            "lib/app/SQ8B64~1.VER",
            "lib/app/\u{e9}.txt",
            "lib/app/dir/__symlink",
            // 展開は途中の lib/<要素>/ も取り除くので、書き出し先の名前が変わる。
            "x.exlib/a/e",
            "notes/lib/app/x",
            "lib/app/x.exlib/a/e",
            "lib/app/lib/x/y",
            "lib/other/plumivox.exe",
            "xlib/app/x",
            // Velopack が選ぶ Update.exe・manifest・stub の名前。
            "Squirrel.exe",
            "lib/app/aSquirrel.exe",
            "tools/SQUIRREL.EXE",
            "lib/app/b.nuspec",
            "B.NUSPEC",
            "lib/app/Update_ExecutionStub.exe",
            "Update_ExecutionStub.exe",
        ] {
            assert!(
                package_pe_entries(&names(&[
                    bad,
                    "a.nuspec",
                    "lib/app/plumivox.exe",
                    "lib/app/Squirrel.exe",
                ]))
                .is_err(),
                "{bad}"
            );
        }
        // 末尾が / のディレクトリ項目と、正規の stub は通す。
        package_pe_entries(&names(&[
            "a.nuspec",
            "lib/app/plumivox.exe",
            "lib/app/Squirrel.exe",
            "lib/app/Plumivox_ExecutionStub.exe",
            "lib/app/Plumivox Velopack Test_ExecutionStub.exe",
            "lib/app/dir/",
        ]))
        .unwrap();
    }

    /// 規則を通った名前は、Velopack と同じ置換の後に導入先の外へ出ず、PE なら検査の対象に入っている。
    #[test]
    fn accepted_names_stay_inside_and_are_inspected_after_velopack_rewrites_them() {
        // velopack 1.2.161 の bundle.rs と同じ式。
        let lib = regex::Regex::new(r"lib[\\\/][^\\\/]*[\\\/]").unwrap();
        let link = regex::Regex::new(".__symlink$").unwrap();
        let tokens = [
            "lib/",
            "lib/app/",
            "lib/a/",
            ".ex",
            "e",
            "x",
            "/",
            ".",
            "..",
            " ",
            "\\",
            "C:",
            ".exe",
            ".dll",
            "__symlink",
            "Squirrel.exe",
            "plumivox.exe",
            "plumivox",
            ".nuspec",
            "_ExecutionStub.exe",
        ];
        let inside = |path: &str| {
            !path.contains(['\\', ':'])
                && !path.starts_with('/')
                && path.split('/').all(|part| !matches!(part, "" | "." | ".."))
        };
        let (mut windows, mut mac) = (0, 0);
        let mut candidates = vec![String::new()];
        for _ in 0..4 {
            candidates = candidates
                .iter()
                .flat_map(|head| tokens.iter().map(move |token| format!("{head}{token}")))
                .collect();
            for name in &candidates {
                // 候補を先頭に置くので、Velopack の「最初の一致」が候補へ移れば分かる。
                let package = names(&[
                    name,
                    "a.nuspec",
                    "lib/app/plumivox.exe",
                    "lib/app/Squirrel.exe",
                ]);
                if let Ok(inspected) = package_pe_entries(&package) {
                    windows += 1;
                    assert!(!name.ends_with("Squirrel.exe"), "{name}");
                    assert!(!name.ends_with(".nuspec"), "{name}");
                    if name.ends_with("_ExecutionStub.exe") {
                        assert!(
                            STUB_ENTRIES
                                .iter()
                                .any(|stub| name.eq_ignore_ascii_case(stub)),
                            "{name}"
                        );
                    }
                    if lib.is_match(name) && !name.ends_with('/') {
                        let path = lib.replace(name, "");
                        assert!(inside(&path), "{name} -> {path}");
                        assert!(!link.is_match(&path), "{name}");
                        let lower = path.to_ascii_lowercase();
                        assert_ne!(lower, "plumivox.exe", "{name}");
                        if lower.ends_with(".exe") || lower.ends_with(".dll") {
                            assert!(inspected.contains(&0), "{name}");
                        }
                    }
                }
                let entries: Vec<(String, u64)> = [
                    name.as_str(),
                    "a.nuspec",
                    MAC_MAIN_EXE_ENTRY,
                    MAC_UPDATER_ENTRY,
                ]
                .iter()
                .map(|item| (item.to_string(), 1))
                .collect();
                if mac_package_names(&entries).is_ok() {
                    mac += 1;
                    if lib.is_match(name) && !name.ends_with('/') {
                        let path = lib.replace(name, "");
                        let path = link.replace(&path, "");
                        assert!(inside(&path), "{name} -> {path}");
                    }
                }
            }
        }
        assert!(windows > 0 && mac > 0);
    }

    #[test]
    fn mac_links_stay_inside_and_nothing_is_placed_under_a_link() {
        let check = |items: &[(&str, Option<&str>)]| {
            let items: Vec<(String, Option<String>)> = items
                .iter()
                .map(|(name, target)| (name.to_string(), target.map(str::to_string)))
                .collect();
            mac_links_are_contained(&items)
        };
        check(&[
            ("lib/app/F/Versions/A/x", None),
            ("lib/app/F/Versions/Current.__symlink", Some("A")),
            ("lib/app/F/x.__symlink", Some("Versions/Current/x")),
            ("lib/app/F/y.__symlink", Some("../F/Versions/")),
            ("a.nuspec", None),
        ])
        .unwrap();
        for target in ["/etc", "..", "../..", "a/../..", "a/..", "", "/"] {
            assert!(
                check(&[("lib/app/l.__symlink", Some(target))]).is_err(),
                "{target}"
            );
        }
        assert!(check(&[("lib/app/d/l.__symlink", Some("../../x"))]).is_err());
        for under in [
            ("lib/app/d/file", None),
            ("lib/app/D/sub/l.__symlink", Some("a")),
        ] {
            let link = ("lib/app/d.__symlink", Some("e"));
            assert!(check(&[link, under]).is_err(), "{}", under.0);
        }
    }

    #[test]
    fn mac_package_names_follow_the_same_element_rules_but_keep_symlinks() {
        let entries = |extra: &str| -> Vec<(String, u64)> {
            ["a.nuspec", MAC_MAIN_EXE_ENTRY, MAC_UPDATER_ENTRY, extra]
                .iter()
                .map(|item| (item.to_string(), 1))
                .collect()
        };
        for bad in [
            "lib/app//x.exe",
            "lib//app/x",
            "lib/app/./x",
            "lib/app/.",
            "lib/app/..",
            "lib/app/x.exe.",
            "lib/app/x.exe ",
            "lib/app. /x",
            "lib/app /x",
            "lib/app/x\n",
            "lib/app/x\0y",
            "",
            "lib/app/dir//",
            "x.exlib/a/e",
            "lib/app/lib/x/y",
            "lib/other/x",
            "lib/app/\u{e9}.__symlink",
            "lib/app/x__symlink",
            "lib/app/x/.__symlink",
            "lib/app/x..__symlink",
            "lib/app/x.__SYMLINK",
            "lib/app/b.nuspec",
            "b.nuspec",
        ] {
            assert!(mac_package_names(&entries(bad)).is_err(), "{bad:?}");
        }
        mac_package_names(&entries("lib/app/Contents/Frameworks/x.__symlink")).unwrap();
        mac_package_names(&entries("lib/app/Contents/Resources/")).unwrap();
    }

    #[test]
    fn mac_package_requires_one_main_executable_and_updater() {
        let entries = |items: &[&str]| -> Vec<(String, u64)> {
            items.iter().map(|item| (item.to_string(), 10)).collect()
        };
        let base = [
            "PlumivoxApp.nuspec",
            "lib/app/Contents/Info.plist",
            "lib/app/Contents/MacOS/plumivox",
            "lib/app/Contents/MacOS/UpdateMac",
            "lib/app/Contents/_CodeSignature/CodeResources",
        ];
        assert_eq!(mac_package_names(&entries(&base)).unwrap(), 50);
        assert!(mac_package_names(&entries(&base[..3])).is_err());
        assert!(mac_package_names(&entries(&base[1..])).is_err());
        for bad in ["lib/app/../x", "/abs", "lib\\app\\x", "C:/x"] {
            let mut items = base.to_vec();
            items.push(bad);
            assert!(mac_package_names(&entries(&items)).is_err(), "{bad}");
        }
        let requirement = developer_id_requirement("ABCDE12345");
        assert!(requirement.starts_with("anchor apple generic"));
        assert!(requirement.ends_with("certificate leaf[subject.OU] = \"ABCDE12345\""));
    }

    /// 本番ビルド（update-feed-test 無し）では、環境変数があっても未署名の許可が効かない。
    #[cfg(not(feature = "update-feed-test"))]
    #[test]
    fn unsigned_override_is_compiled_out_of_production_builds() {
        // 環境変数を書き換えずに判定だけを見る（並行テストへ影響させない）。
        assert!(!unsigned_allowed_for_test());
    }
}
