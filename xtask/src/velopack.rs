//! Setup（Velopack）の梱包・公開・隔離E2E。
//!
//! AGENTS.md の「CI の手順は Rust、PowerShell スクリプトを使わない」に従い、Remnifold の
//! `scripts/velopack/pack-windows.ps1`・`publish-r2.ps1` に相当する処理をここで行う。外部ツールは
//! Velopack CLI（`vpk`。NuGet の最新安定版で、Cargo.toml の velopack crate の版と一致するもの）、署名の
//! Sigilune、R2 転送と版の解決の curl だけを呼ぶ。
//!
//! - `velopack-pack`: `vpk pack` で Setup・`releases.win.json`・full nupkg を作る。`--sign` は Sigilune の
//!   署名テンプレートで全 PE と Setup に署名し、署名後に nupkg 内の全 PE と Setup の署名者を検証する
//!   （アプリが適用前に行う検査に通らない一式は配信しない）。`--binary` を渡すと cargo を動かさない
//!   （CI では署名用 Secrets を渡す step で cargo・build script を動かさないため、先の step のビルド物を渡す）。
//! - `velopack-publish`: 公開バケット `plumivox-updates` の `velopack/` へ置く。版付きの成果物は新規作成のみ
//!   （既存なら内容を照合し、違えば失敗）、固定名（最新を指す Setup・`releases.<channel>.json` など）は
//!   置き換え、`releases.<channel>.json` を最後に置く。全て成功した後に旧版を清掃する（`prune.rs`。
//!   最新と直前の 1 版を残す。失敗は警告にとどめ、配信は成功のまま）。公開済みより古い版は、`--allow-older`
//!   が無ければ最初の PUT より前に拒否する。
//! - `test-setup-velopack-e2e`: テスト用 packId で未署名の 9.0.0・9.0.1 を梱包し、
//!   `tests/setup_velopack_e2e.rs` を起動する（本物の導入・登録・Run キーの値には触れない）。
mod prune;

use crate::{
    Result, cargo_build, cargo_build_package, quiet,
    r2::{MAX_FILE, PutMode, Store, Transient},
    root,
};
use sha2::{Digest, Sha256};
use std::{
    env, fs,
    path::{Path, PathBuf},
    process::Command,
    thread,
    time::Duration,
};

/// 本番の packId（`Plumivox` は既存の `%LOCALAPPDATA%\Plumivox` と衝突するため使わない）。
pub(crate) const PROD_PACK_ID: &str = "PlumivoxApp";
/// 隔離E2E用の packId。本番の Run 値・Uninstall の項目・導入先と衝突しない。
pub(crate) const TEST_PACK_ID: &str = "PlumivoxVelopackTest";
/// vpk の版一覧（最新安定版の解決に使う。crate の版との一致は `require_vpk` が照合する）。
const VPK_INDEX_URL: &str = "https://api.nuget.org/v3-flatcontainer/vpk/index.json";
/// 公開バケットの名前と、その中の配信フォルダー（アプリの FEED_URL は `https://plumivox-updates.kagayoi.com/velopack`）。
const UPDATE_BUCKET: &str = "plumivox-updates";
const FEED_PREFIX: &str = "velopack/";
/// 公開用の資格情報の環境変数の接頭辞（CI 成果物用の `PLUMIVOX_R2_` とは別の鍵を使う）。
const UPDATE_ENV_PREFIX: &str = "PLUMIVOX_UPDATES_R2_";
/// `update-feed-test` 機能付きビルドにだけ含まれる文字列。署名梱包でテスト用ビルドを拒否するために使う。
const TEST_BUILD_MARKER: &[u8] = b"PLUMIVOX_UPDATE_FEED_DIR";
/// E2E で梱包する2つの版（9.0.0 を導入し、9.0.1 へ更新する）。
const E2E_VERSIONS: [&str; 2] = ["9.0.0", "9.0.1"];

pub fn execute(args: &[String]) -> Result {
    match args.first().map(String::as_str) {
        Some("velopack-pack") => {
            let options = PackOptions::parse(&args[1..])?;
            pack(&options)
        }
        Some("velopack-publish") => {
            let options = PublishOptions::parse(&args[1..])?;
            publish(&options)
        }
        Some("test-setup-velopack-e2e") => e2e(&args[1..]),
        _ => Err("unknown Velopack command".into()),
    }
}

/// `--name value` と `--flag` の組を読む。`flags` は値を取らない名前。重複と未知の名前は拒否する。
fn parse_options(
    args: &[String],
    valued: &[&str],
    flags: &[&str],
) -> Result<std::collections::BTreeMap<String, Option<String>>> {
    let mut options = std::collections::BTreeMap::new();
    let mut index = 0;
    while index < args.len() {
        let name = args[index].as_str();
        let value = if flags.contains(&name) {
            None
        } else if valued.contains(&name) {
            index += 1;
            Some(
                args.get(index)
                    .filter(|value| !value.is_empty() && !value.starts_with("--"))
                    .ok_or_else(|| format!("{name}に値が必要です"))?
                    .clone(),
            )
        } else {
            return Err(format!("未知のオプションです: {name}").into());
        };
        if options.insert(name.to_string(), value).is_some() {
            return Err(format!("{name}が重複しています").into());
        }
        index += 1;
    }
    Ok(options)
}

fn absolute(value: &str, label: &str) -> Result<PathBuf> {
    let path = PathBuf::from(value);
    if !path.is_absolute()
        || path
            .components()
            .any(|part| matches!(part, std::path::Component::ParentDir))
    {
        return Err(format!("{label}には親参照を含まない絶対パスを指定してください").into());
    }
    Ok(path)
}

fn valid_pack_id(id: &str) -> bool {
    id.chars().next().is_some_and(|c| c.is_ascii_alphabetic())
        && id.chars().all(|c| c.is_ascii_alphanumeric())
}

fn valid_version(version: &str) -> bool {
    let parts: Vec<_> = version.split('.').collect();
    parts.len() == 3
        && parts.iter().all(|part| {
            !part.is_empty()
                && part.bytes().all(|b| b.is_ascii_digit())
                && (part.len() == 1 || !part.starts_with('0'))
        })
}

/// `Cargo.toml` の `[package]` の版（cargo を動かさずに読む。署名 step でも使えるようにするため）。
pub(crate) fn package_version(manifest: &str) -> Result<String> {
    let pattern = regex::Regex::new(r#"(?ms)^\[package\]\s*$.*?^version\s*=\s*"([^"]+)"\s*$"#)?;
    let version = pattern
        .captures(manifest)
        .and_then(|captures| captures.get(1))
        .map(|found| found.as_str().to_string())
        .ok_or("Cargo.tomlの[package]のversionを読めません")?;
    if !valid_version(&version) {
        return Err("Cargo.tomlのversionがx.y.zではありません".into());
    }
    Ok(version)
}

#[derive(Debug, PartialEq, Eq)]
pub(crate) struct PackOptions {
    /// 空の作業フォルダー（payload・packages・temp を作る）。
    pub(crate) work: PathBuf,
    /// Sigilune で署名し、署名者を検証する（本番の packId・Cargo の版だけ）。
    pub(crate) sign: bool,
    pub(crate) pack_id: String,
    /// 省略時は Cargo.toml の版。
    pub(crate) version: Option<String>,
    /// ビルド済みの plumivox.exe。指定すると cargo を動かさない。
    pub(crate) binary: Option<PathBuf>,
}

impl PackOptions {
    fn parse(args: &[String]) -> Result<Self> {
        let options = parse_options(
            args,
            &["--work", "--pack-id", "--version", "--binary"],
            &["--sign"],
        )?;
        let value = |name: &str| options.get(name).cloned().flatten();
        let parsed = Self {
            work: absolute(
                &value("--work").ok_or("--work（空の作業フォルダー）が必要です")?,
                "--work",
            )?,
            sign: options.contains_key("--sign"),
            pack_id: value("--pack-id").unwrap_or_else(|| PROD_PACK_ID.into()),
            version: value("--version"),
            binary: value("--binary")
                .map(|binary| absolute(&binary, "--binary"))
                .transpose()?,
        };
        parsed.validate()?;
        Ok(parsed)
    }

    /// 組合せの検査。署名はテスト用の packId・版と併用できない（テスト用の一式に本番の署名をしない）。
    fn validate(&self) -> Result {
        if !valid_pack_id(&self.pack_id) {
            return Err("packIdは英字で始まる英数字にしてください".into());
        }
        if let Some(version) = &self.version
            && !valid_version(version)
        {
            return Err("--versionはx.y.zで指定してください".into());
        }
        if self.sign && (self.pack_id != PROD_PACK_ID || self.version.is_some()) {
            return Err("--signは--pack-id・--version（隔離検証用）と併用できません".into());
        }
        if !self.sign && self.pack_id == PROD_PACK_ID && self.version.is_none() {
            // 本番の packId の未署名梱包は、配信すると全利用者の適用前の検査で拒否される一式になる。
            println!("注意: 本番packIdを未署名で梱包します（配信には使えません）");
        }
        Ok(())
    }

    fn is_test_package(&self) -> bool {
        self.pack_id != PROD_PACK_ID
    }
}

/// `child` が `parent` 自身かその配下か。Windows はパスの大小文字と区切りを区別しないため、そろえて比べる。
fn inside(child: &Path, parent: &Path) -> bool {
    #[cfg(windows)]
    {
        let normalize = |path: &Path| path.to_string_lossy().replace('/', "\\").to_lowercase();
        let (child, parent) = (normalize(child), normalize(parent));
        child == parent || child.starts_with(&format!("{}\\", parent.trim_end_matches('\\')))
    }
    #[cfg(not(windows))]
    {
        child.starts_with(parent)
    }
}

/// 作業フォルダーが、リンク（reparse point）を含まない既存の空フォルダーか。
fn require_empty_plain_directory(work: &Path) -> Result {
    let metadata = fs::symlink_metadata(work)
        .map_err(|_| "作業フォルダーは既存の空フォルダーにしてください")?;
    if !metadata.is_dir() || fs::read_dir(work)?.next().is_some() {
        return Err("作業フォルダーは既存の空フォルダーにしてください".into());
    }
    for ancestor in work.ancestors() {
        let metadata = fs::symlink_metadata(ancestor)?;
        #[cfg(windows)]
        {
            use std::os::windows::fs::MetadataExt;
            if metadata.file_attributes() & 0x400 != 0 {
                return Err(
                    format!("作業パスにreparse pointがあります: {}", ancestor.display()).into(),
                );
            }
        }
        if metadata.file_type().is_symlink() {
            return Err(format!("作業パスにリンクがあります: {}", ancestor.display()).into());
        }
    }
    if inside(work, &root()) {
        return Err("作業フォルダーはリポジトリの外にしてください".into());
    }
    Ok(())
}

/// `Cargo.toml` の velopack crate の版（`=` の固定指定の右側）。
pub(crate) fn velopack_crate_version(manifest: &str) -> Result<String> {
    let pattern = regex::Regex::new(r#"(?m)^velopack\s*=\s*\{[^}]*version\s*=\s*"=?([^"]+)""#)?;
    pattern
        .captures(manifest)
        .and_then(|captures| captures.get(1))
        .map(|found| found.as_str().to_string())
        .ok_or_else(|| "Cargo.tomlのvelopack crateの版を読めません".into())
}

/// NuGet の版一覧（`index.json`）から、プレリリースを除く最新の版を選ぶ。
pub(crate) fn latest_stable_vpk(index_json: &str) -> Result<String> {
    let index: serde_json::Value = serde_json::from_str(index_json)?;
    index["versions"]
        .as_array()
        .into_iter()
        .flatten()
        .filter_map(|version| version.as_str())
        .rfind(|version| !version.contains('-'))
        .map(str::to_string)
        .ok_or_else(|| "NuGetからvpkの最新安定版を解決できません".into())
}

/// vpk を用意する。NuGet の最新安定版を解決し、Cargo.toml の velopack crate の版と一致しなければ
/// 止める（crate と vpk の版が食い違うと nupkg・更新形式の互換が崩れる恐れがあるため）。`--version` は無いので
/// 導入済みの vpk は `--help` の見出しで照合する（色付けの制御文字は除く）。導入済みの版が違う・未導入なら
/// `dotnet tool install --global vpk --version <版>` で入れ直す（グローバルツールは PC で1つ）。
fn require_vpk() -> Result {
    let crate_version = velopack_crate_version(&fs::read_to_string(root().join("Cargo.toml"))?)?;
    let index = quiet(Command::new("curl").args(["-fsSL", "--max-time", "30", VPK_INDEX_URL]))
        .output()
        .map_err(|_| "curlを起動できません（NuGetからvpkの最新安定版を解決するために必要です）")?;
    if !index.status.success() {
        return Err("NuGetからvpkの版一覧を取得できません".into());
    }
    let latest = latest_stable_vpk(&String::from_utf8_lossy(&index.stdout))?;
    if latest != crate_version {
        return Err(format!(
            "velopack crate（{crate_version}）とvpkの最新安定版（{latest}）が違います。crateを最新安定版へ更新して再実行してください"
        )
        .into());
    }
    if installed_vpk_matches(&crate_version)? {
        return Ok(());
    }
    // 版が違う・未導入なら、グローバルツールとして入れ直す（他のリポジトリの release スクリプトと同じ方式）。
    // 未導入での uninstall の失敗は無視する。
    let install = format!("dotnet tool install --global vpk --version {crate_version}");
    println!("vpk {crate_version} をグローバルツールとして導入します...");
    let _ = quiet(Command::new("dotnet").args(["tool", "uninstall", "--global", "vpk"])).output();
    let installed = quiet(Command::new("dotnet").args([
        "tool",
        "install",
        "--global",
        "vpk",
        "--version",
        &crate_version,
    ]))
    .output()
    .map_err(|_| format!("dotnetを起動できません。{install} で導入してください"))?;
    if !installed.status.success() {
        return Err(format!("vpkの導入に失敗しました。{install} を確認してください").into());
    }
    if !installed_vpk_matches(&crate_version)? {
        return Err(format!(
            "Velopack CLI {crate_version} を起動できません。{install} と PATH（%USERPROFILE%\\.dotnet\\tools）を確認してください"
        )
        .into());
    }
    Ok(())
}

/// PATH 上の `vpk --help` の見出しが `Velopack CLI <版>` と一致するか（色付けの制御文字は除く）。
/// vpk が起動できないときは false。
fn installed_vpk_matches(version: &str) -> Result<bool> {
    let Ok(output) = quiet(Command::new("vpk").arg("--help")).output() else {
        return Ok(false);
    };
    let text = String::from_utf8_lossy(&output.stdout).into_owned()
        + &String::from_utf8_lossy(&output.stderr);
    let plain = regex::Regex::new("\u{1b}\\[[0-9;]*m")?.replace_all(&text, "");
    Ok(
        regex::Regex::new(&format!(r"\bVelopack CLI {}\b", regex::escape(version)))?
            .is_match(&plain),
    )
}

fn contains_bytes(haystack: &[u8], needle: &[u8]) -> bool {
    haystack
        .windows(needle.len())
        .any(|window| window == needle)
}

/// nupkg の中の名前を確かめ、署名を検査すべき PE（.exe・.dll）の名前を返す。アプリの
/// `src/app_update/trust.rs` と同じ条件（曖昧な名前と Velopack の展開で別の意味になる名前の拒否、
/// 主実行ファイル・Squirrel.exe・ルートの nuspec がちょうど1つずつ）。
pub(crate) fn package_pe_names(names: &[String]) -> Result<Vec<String>> {
    let (mut main, mut updater, mut nuspec) = (0, 0, 0);
    let mut pes = Vec::new();
    for name in names {
        let lower = name.to_ascii_lowercase();
        let last = name.split('/').count() - 1;
        let ambiguous = name.contains(['\\', ':', '~'])
            || !name.is_ascii()
            || name.split('/').enumerate().any(|(index, part)| {
                (part.is_empty() && (index != last || last == 0))
                    || part.ends_with(['.', ' '])
                    || part.chars().any(char::is_control)
            });
        // Velopack は固定されていない `lib[\\/][^\\/]*[\\/]` の最初の一致を取り除いて書き出す。
        let misplaced_lib = name.match_indices("lib/").any(|(index, found)| {
            name[index + found.len()..].contains('/')
                && !(index == 0 && name.starts_with("lib/app/"))
        });
        let is_updater = lower.ends_with("squirrel.exe");
        let is_nuspec = lower.ends_with(".nuspec");
        if ambiguous
            || misplaced_lib
            || lower.ends_with("__symlink")
            || (is_updater && name != "lib/app/Squirrel.exe")
            // stub は vpk が題名から名付ける（`pack` の本番とテスト用の題名）。
            || (lower.ends_with("_executionstub.exe")
                && ![
                    "lib/app/Plumivox_ExecutionStub.exe",
                    "lib/app/Plumivox Velopack Test_ExecutionStub.exe",
                ]
                .iter()
                .any(|stub| name.eq_ignore_ascii_case(stub)))
            || (is_nuspec && (name.contains('/') || !name.ends_with(".nuspec")))
        {
            return Err(format!("nupkgに許可されない名前があります: {name}").into());
        }
        if lower.ends_with(".exe") || lower.ends_with(".dll") {
            pes.push(name.clone());
        }
        main += usize::from(name.eq_ignore_ascii_case("lib/app/plumivox.exe"));
        updater += usize::from(is_updater);
        nuspec += usize::from(is_nuspec);
    }
    if main != 1 || updater != 1 {
        return Err(
            "nupkgにはlib/app/plumivox.exeとlib/app/Squirrel.exeがちょうど1つずつ必要です".into(),
        );
    }
    if nuspec != 1 {
        return Err("nupkgにはルートの.nuspecがちょうど1つ必要です".into());
    }
    Ok(pes)
}

fn sha256_hex(bytes: &[u8]) -> String {
    Sha256::digest(bytes)
        .iter()
        .map(|byte| format!("{byte:02x}"))
        .collect()
}

/// 梱包する。出力は `<work>/packages`（Setup・版付き Setup・`releases.win.json`・full nupkg など）。
pub(crate) fn pack(options: &PackOptions) -> Result {
    if !cfg!(windows) {
        return Err("Windows版のSetupはWindows x64で梱包してください".into());
    }
    require_empty_plain_directory(&options.work)?;
    require_vpk()?;
    let version = match &options.version {
        Some(version) => version.clone(),
        None => package_version(&fs::read_to_string(root().join("Cargo.toml"))?)?,
    };
    let payload = options.work.join("payload");
    let packages = options.work.join("packages");
    let temp = options.work.join("temp");
    for directory in [&payload, &packages, &temp] {
        fs::create_dir(directory)?;
    }
    // 実行ファイル。--binary が無ければ既定の機能だけで release ビルドする（update-feed-test を含めない）。
    let binary = match &options.binary {
        Some(binary) => {
            if !fs::symlink_metadata(binary).is_ok_and(|meta| meta.is_file()) {
                return Err("--binaryには既存のplumivox.exeを指定してください".into());
            }
            binary.clone()
        }
        None => cargo_build(
            &[
                "build",
                "--locked",
                "--release",
                "--bin",
                "plumivox",
                "--target",
                "x86_64-pc-windows-msvc",
            ],
            &["plumivox"],
        )?
        .executable("plumivox")?
        .to_path_buf(),
    };
    let bytes = fs::read(&binary)?;
    if options.sign && contains_bytes(&bytes, TEST_BUILD_MARKER) {
        return Err("update-feed-test機能付きのビルドには署名できません".into());
    }
    fs::write(payload.join("plumivox.exe"), &bytes)?;
    for name in ["LICENSE", "README.md", "CHANGELOG.md"] {
        fs::copy(root().join(name), payload.join(name))?;
    }
    let licenses = root().join("dist").join("THIRD-PARTY-LICENSES.txt");
    if licenses.is_file() {
        fs::copy(&licenses, payload.join("THIRD-PARTY-LICENSES.txt"))?;
    } else if options.sign {
        return Err("dist/THIRD-PARTY-LICENSES.txtがありません（先に cargo xtask licenses を実行してください）".into());
    }
    let test = options.is_test_package();
    let mut arguments: Vec<String> = [
        "pack",
        "--packId",
        &options.pack_id,
        // テスト用は題名も変え、万一ショートカットや一覧に出ても本番と取り違えないようにする。
        "--packTitle",
        if test {
            "Plumivox Velopack Test"
        } else {
            "Plumivox"
        },
        "--packAuthors",
        "Kagayoi",
        "--packVersion",
        &version,
        "--channel",
        "win",
        "--runtime",
        "win-x64",
        "--instLocation",
        "PerUser",
        "--mainExe",
        "plumivox.exe",
        "--packDir",
        payload.to_str().ok_or("作業パスがUTF-8ではありません")?,
        "--outputDir",
        packages.to_str().ok_or("作業パスがUTF-8ではありません")?,
        // 本番はスタートメニューだけ（引数なしの起動は案内を表示する）。テスト用は本物のスタートメニュー・
        // デスクトップへショートカットを作らない（Velopack はショートカットを既知フォルダーへ作り、
        // 環境変数の差し替えでは隔離できないため）。
        "--shortcuts",
        if test { "" } else { "StartMenuRoot" },
        "--noPortable",
        "--delta",
        "None",
    ]
    .iter()
    .map(|value| value.to_string())
    .collect();
    #[cfg(windows)]
    if options.sign {
        let sigilune = crate::windows_signing::sigilune()?;
        // 梱包の前にログインし、認証の失敗を早く検出する（有効なセッションは再利用する）。
        crate::run(Command::new(&sigilune).arg("login"))?;
        // Velopack はファイルごとに署名テンプレートを実行する。1 ファイルずつ直列に署名し、
        // Sigilune が署名後に有効性・署名者・タイムスタンプを検証する。--replace は既存の署名を置き換える。
        arguments.extend([
            "--signParallel".to_string(),
            "1".to_string(),
            "--signTemplate".to_string(),
            format!(
                "\"{}\" sign --replace --description Plumivox {{{{file}}}}",
                sigilune.display()
            ),
        ]);
    }
    // Setup と Velopack の更新ツールに同じアイコンを使う。
    arguments.extend([
        "--icon".to_string(),
        root()
            .join("assets/icon/plumivox.ico")
            .display()
            .to_string(),
    ]);
    // vpk とその子の一時ファイルを、梱包専用のフォルダーに閉じる。
    let status = quiet(
        Command::new("vpk")
            .args(&arguments)
            .env("TEMP", &temp)
            .env("TMP", &temp)
            .current_dir(&options.work),
    )
    .status()?;
    if !status.success() {
        return Err(format!("vpk packが失敗しました ({status})").into());
    }
    let setup = packages.join(format!("{}-win-Setup.exe", options.pack_id));
    let nupkg = packages.join(format!("{}-{version}-full.nupkg", options.pack_id));
    for required in [&setup, &nupkg, &packages.join("releases.win.json")] {
        if !required.is_file() {
            return Err(format!("梱包の出力がありません: {}", required.display()).into());
        }
    }
    // 版付きの不変名の Setup も置く（固定名の Setup は最新版を指す URL として毎回置き換える）。
    fs::copy(
        &setup,
        packages.join(format!("{}-{version}-win-Setup.exe", options.pack_id)),
    )?;
    let mut archive = zip::ZipArchive::new(fs::File::open(&nupkg)?)?;
    let names = (0..archive.len())
        .map(|index| Ok(archive.by_index_raw(index)?.name()?.to_string()))
        .collect::<Result<Vec<_>>>()?;
    let pes = package_pe_names(&names)?;
    #[cfg(windows)]
    if options.sign {
        // アプリ（src/app_update/trust.rs）は適用前に、nupkg 内の全ての PE の署名者を同じ CN で照合する。
        // 配信前に同じ検査（加えて Certum の発行者・タイムスタンプ）を通し、通らない一式は配信しない。
        crate::windows_signing::verify(&setup)?;
        for (index, name) in pes.iter().enumerate() {
            let extracted = temp.join(format!("verify-{index}.bin"));
            {
                let mut entry = archive.by_name(name)?;
                let mut file = fs::File::create(&extracted)?;
                std::io::copy(&mut entry, &mut file)?;
            }
            let verified = crate::windows_signing::verify(&extracted);
            let _ = fs::remove_file(&extracted);
            verified.map_err(|error| format!("{name}: {error}"))?;
        }
        println!("nupkg内の{}個のPEの署名者を確認しました", pes.len());
    }
    #[cfg(not(windows))]
    let _ = pes;
    println!(
        "Setup: {} (SHA256 {})",
        setup.display(),
        sha256_hex(&fs::read(&setup)?)
    );
    Ok(())
}

#[derive(Debug, PartialEq, Eq)]
struct PublishOptions {
    packages: PathBuf,
    channel: String,
    pack_id: String,
    dry_run: bool,
    /// 公開済みより古い版の配信（ロールバック）を許す。既定では、公開済みの版より古い版は何も置かずに拒否する。
    allow_older: bool,
}

impl PublishOptions {
    fn parse(args: &[String]) -> Result<Self> {
        let options = parse_options(
            args,
            &["--packages", "--channel", "--pack-id"],
            &["--dry-run", "--allow-older"],
        )?;
        let value = |name: &str| options.get(name).cloned().flatten();
        let parsed = Self {
            packages: absolute(
                &value("--packages").ok_or("--packages（梱包の出力フォルダー）が必要です")?,
                "--packages",
            )?,
            channel: value("--channel").unwrap_or_else(|| "win".into()),
            pack_id: value("--pack-id").unwrap_or_else(|| PROD_PACK_ID.into()),
            dry_run: options.contains_key("--dry-run"),
            allow_older: options.contains_key("--allow-older"),
        };
        if !parsed
            .channel
            .bytes()
            .all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || b == b'-')
            || parsed.channel.is_empty()
        {
            return Err("channelは小文字英数字とハイフンにしてください".into());
        }
        if !valid_pack_id(&parsed.pack_id) {
            return Err("packIdは英字で始まる英数字にしてください".into());
        }
        Ok(parsed)
    }
}

/// 公開する1ファイル。
#[derive(Debug, PartialEq, Eq)]
struct Upload {
    name: String,
    /// 版付きの成果物（新規作成のみ）。偽なら固定名（置き換え）。
    immutable: bool,
    content_type: &'static str,
    cache_control: &'static str,
}

/// 置く順。最新を指す一覧（`releases.<channel>.json`）を最後に置き、クライアントから未配信の nupkg が
/// 見える時間を作らない。
fn order(name: &str) -> u8 {
    if name.starts_with("releases.") && name.ends_with(".json") {
        3
    } else if name.starts_with("RELEASES") {
        2
    } else if name.starts_with("assets.") && name.ends_with(".json") {
        1
    } else {
        0
    }
}

/// フォルダーの中身から、置くファイルと順序を決める。必要なファイルが無い・名前が想定外なら失敗する。
fn plan_uploads(names: &[String], channel: &str, pack_id: &str) -> Result<Vec<Upload>> {
    let versioned = regex::Regex::new(r"\d+\.\d+\.\d+")?;
    let mut uploads = Vec::new();
    for name in names {
        if name.is_empty()
            || !name
                .bytes()
                .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'.' | b'-' | b'_'))
            || name.starts_with('.')
        {
            return Err(format!("公開できない名前です: {name}").into());
        }
        let immutable = name.ends_with(".nupkg") || versioned.is_match(name);
        let content_type = if name.ends_with(".json") {
            "application/json"
        } else if name.ends_with(".exe") {
            "application/vnd.microsoft.portable-executable"
        } else if name.starts_with("RELEASES") {
            "text/plain; charset=utf-8"
        } else {
            "application/octet-stream"
        };
        uploads.push(Upload {
            name: name.clone(),
            immutable,
            content_type,
            cache_control: if immutable {
                "public, max-age=31536000, immutable"
            } else {
                "no-cache, must-revalidate"
            },
        });
    }
    let manifest = format!("releases.{channel}.json");
    if !uploads.iter().any(|upload| upload.name == manifest) {
        return Err(format!("{manifest}がありません").into());
    }
    if !uploads.iter().any(|upload| {
        upload.name.starts_with(&format!("{pack_id}-")) && upload.name.ends_with("-full.nupkg")
    }) {
        return Err("full nupkgがありません".into());
    }
    uploads.sort_by(|a, b| (order(&a.name), &a.name).cmp(&(order(&b.name), &b.name)));
    Ok(uploads)
}

fn publish(options: &PublishOptions) -> Result {
    let mut names = Vec::new();
    for entry in fs::read_dir(&options.packages)? {
        let entry = entry?;
        let metadata = fs::symlink_metadata(entry.path())?;
        if metadata.is_dir() {
            continue;
        }
        if !metadata.is_file() {
            return Err("梱包の出力に通常ファイル以外があります".into());
        }
        names.push(
            entry
                .file_name()
                .to_str()
                .ok_or("ファイル名がUTF-8ではありません")?
                .to_string(),
        );
    }
    let uploads = plan_uploads(&names, &options.channel, &options.pack_id)?;
    if options.dry_run {
        for upload in &uploads {
            println!(
                "{:<10} {FEED_PREFIX}{}",
                if upload.immutable {
                    "immutable"
                } else {
                    "replace"
                },
                upload.name
            );
        }
        return Ok(());
    }
    // 公開バケット以外（非公開の CI 成果物バケットなど）へ誤って書かない。
    if env::var(format!("{UPDATE_ENV_PREFIX}BUCKET")).as_deref() != Ok(UPDATE_BUCKET) {
        return Err(format!("{UPDATE_ENV_PREFIX}BUCKETは{UPDATE_BUCKET}にしてください").into());
    }
    let store = Store::from_env_prefix(UPDATE_ENV_PREFIX)?;
    // 最初の PUT より前に、公開済みより古い版の再配信（旧版の再実行）を拒否する。旧版の成果物は清掃で消えているため、
    // 版付きの照合で止まらず、固定名の Setup と一覧が旧版へ置き換わってしまう。
    prune::ensure_not_older(&store, options)?;
    publish_uploads(&store, &options.packages, &uploads)?;
    println!("https://{UPDATE_BUCKET}.kagayoi.com/{FEED_PREFIX} へ公開しました");
    // 旧版の清掃は配信の全工程に成功した後にだけ行う。補助の処理なので、失敗しても配信は成功のままにする。
    match prune::prune(&store, options) {
        Ok(0) => println!("旧版の清掃: 削除する対象はありません"),
        Ok(count) => println!("旧版の清掃: {count}件を削除しました"),
        Err(error) => {
            eprintln!("警告: 旧版の清掃を行いませんでした（配信は成功しています）: {error}")
        }
    }
    Ok(())
}

/// 配信の PUT・読み直し1件あたりの試行回数と間隔。同じタグの再実行は再梱包で内容が変わるため、
/// 一時的な失敗はこの実行の中で吸収する。
const PUBLISH_ATTEMPTS: u32 = 3;
const PUBLISH_RETRY_DELAY: Duration = Duration::from_secs(if cfg!(test) { 0 } else { 5 });

/// 接続・転送の失敗と 5xx（[`Transient`]）だけを再試行する。4xx（412 を含む）はそのまま返す。
fn retry<T>(mut operation: impl FnMut() -> Result<T>) -> Result<T> {
    let mut attempt = 1;
    loop {
        match operation() {
            Err(error) if attempt < PUBLISH_ATTEMPTS && error.is::<Transient>() => {
                eprintln!("警告: 再試行します: {error}");
                thread::sleep(PUBLISH_RETRY_DELAY);
                attempt += 1;
            }
            result => return result,
        }
    }
}

/// 計画どおりに置き、置いた内容を読み直して照合する。
fn publish_uploads(store: &Store, directory: &Path, uploads: &[Upload]) -> Result {
    for upload in uploads {
        let path = directory.join(&upload.name);
        let local = fs::read(&path)?;
        if local.len() > MAX_FILE {
            return Err(format!("{}が上限を超えています", upload.name).into());
        }
        let key = format!("{FEED_PREFIX}{}", upload.name);
        let mode = if upload.immutable {
            PutMode::CreateOnly
        } else {
            PutMode::Overwrite
        };
        // PUT が実は成功していて応答だけ失った場合、再試行は 412 になり、下の内容照合で成功になる。
        let status = retry(|| {
            store.put_object(&key, &path, mode, upload.content_type, upload.cache_control)
        })?;
        // 版付きの既存オブジェクトは上書きせず、内容が同じなら成功（再実行）とし、違えば失敗にする。
        // 手元より長い別内容も照合まで進めるため、取得の上限は手元の長さではなく MAX_FILE にする。
        let remote = retry(|| store.get_object(&key, MAX_FILE))?
            .ok_or_else(|| format!("{key}を保存後に読み直せません"))?;
        if sha256_hex(&remote) != sha256_hex(&local) {
            return Err(if status == 412 {
                format!("{key}は既に別の内容で公開されています（上書きしません）")
            } else {
                format!("{key}の保存内容が一致しません")
            }
            .into());
        }
        println!(
            "  {} {key}",
            match (upload.immutable, status) {
                (true, 412) => "exists",
                (true, _) => "created",
                _ => "replaced",
            }
        );
    }
    Ok(())
}

/// 隔離E2E。テスト用 packId の 9.0.0・9.0.1 を未署名で梱包し、`tests/setup_velopack_e2e.rs` を起動する。
fn e2e(args: &[String]) -> Result {
    if !args.is_empty() {
        return Err("test-setup-velopack-e2eは引数を取りません（出力先はPLUMIVOX_SETUP_VELOPACK_E2E_OUTPUT_DIR）".into());
    }
    if !cfg!(windows) {
        return Err("Setup（Velopack）E2EはWindowsで実行してください".into());
    }
    require_vpk()?;
    // 出力先。未指定時は他の E2E と同じくユーザーの一時フォルダー配下の Codex/Plumivox/<乱数>。
    let work = match env::var_os("PLUMIVOX_SETUP_VELOPACK_E2E_OUTPUT_DIR").filter(|v| !v.is_empty())
    {
        Some(path) => absolute(
            path.to_str().ok_or("出力先がUTF-8ではありません")?,
            "PLUMIVOX_SETUP_VELOPACK_E2E_OUTPUT_DIR",
        )?,
        None => env::temp_dir().join("Codex").join("Plumivox").join(format!(
            "velopack-{}-{}",
            std::process::id(),
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)?
                .as_nanos()
        )),
    };
    if inside(&work, &root()) {
        return Err("E2Eの出力先はリポジトリの外にしてください".into());
    }
    if work.exists() {
        require_empty_plain_directory(&work)?;
    } else {
        fs::create_dir_all(&work)?;
    }
    let build = work.join("build");
    fs::create_dir(&build)?;
    let mut stub = None;
    for version in E2E_VERSIONS {
        // 版ごとに `--version` の表示を変えたテスト用ビルド（option_env! の変化で bin だけが再リンクされる）。
        let artifacts = cargo_build_package(
            "Cargo.toml",
            &[
                "build",
                "--locked",
                "--features",
                "update-feed-test,test-fixture",
                "--bin",
                "plumivox",
                "--bin",
                "plumivox-cli-stub",
            ],
            &["plumivox", "plumivox-cli-stub"],
            &[("PLUMIVOX_TEST_PACK_VERSION", version)],
        )?;
        let directory = build.join(version);
        fs::create_dir(&directory)?;
        fs::copy(
            artifacts.executable("plumivox")?,
            directory.join("plumivox.exe"),
        )?;
        if stub.is_none() {
            let copy = build.join("plumivox-cli-stub.exe");
            fs::copy(artifacts.executable("plumivox-cli-stub")?, &copy)?;
            stub = Some(copy);
        }
        let pack_work = work.join(format!("pack-{version}"));
        fs::create_dir(&pack_work)?;
        pack(&PackOptions {
            work: pack_work,
            sign: false,
            pack_id: TEST_PACK_ID.into(),
            version: Some(version.into()),
            binary: Some(directory.join("plumivox.exe")),
        })?;
    }
    let feed = |version: &str| work.join(format!("pack-{version}")).join("packages");
    let status = quiet(
        Command::new(crate::cargo())
            .current_dir(root())
            .args([
                "test",
                "--locked",
                "--features",
                "test-fixture,update-feed-test",
                "--test",
                "setup_velopack_e2e",
                "--",
                "--nocapture",
                "--test-threads=1",
            ])
            .env_remove("PLUMIVOX_TEST_PACK_VERSION")
            .env("PLUMIVOX_VELOPACK_E2E_OUTPUT_DIR", work.join("suite"))
            .env(
                "PLUMIVOX_VELOPACK_E2E_SETUP",
                feed(E2E_VERSIONS[0]).join(format!("{TEST_PACK_ID}-win-Setup.exe")),
            )
            .env("PLUMIVOX_VELOPACK_E2E_FEED_V1", feed(E2E_VERSIONS[0]))
            .env("PLUMIVOX_VELOPACK_E2E_FEED_V2", feed(E2E_VERSIONS[1]))
            .env(
                "PLUMIVOX_VELOPACK_E2E_STUB",
                stub.ok_or("CLIスタブがビルドされませんでした")?,
            ),
    )
    .status()?;
    println!("Setup（Velopack）E2Eの出力: {}", work.display());
    if !status.success() {
        return Err(format!("Setup（Velopack）E2Eが失敗しました ({status})").into());
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn strings(items: &[&str]) -> Vec<String> {
        items.iter().map(|item| item.to_string()).collect()
    }

    fn work_text() -> String {
        env::temp_dir()
            .join("velopack-work")
            .to_str()
            .unwrap()
            .to_string()
    }

    mod parse_options {
        use super::*;

        const VALUED: &[&str] = &["--work", "--version"];
        const FLAGS: &[&str] = &["--sign"];

        fn parse(args: &[&str]) -> Result<std::collections::BTreeMap<String, Option<String>>> {
            parse_options(&strings(args), VALUED, FLAGS)
        }

        #[test]
        fn a_valued_option_keeps_its_value() {
            let options = parse(&["--work", "/w"]).unwrap();
            assert_eq!(options.get("--work"), Some(&Some("/w".to_string())));
        }

        #[test]
        fn a_flag_has_no_value() {
            let options = parse(&["--sign"]).unwrap();
            assert_eq!(options.get("--sign"), Some(&None));
        }

        #[test]
        fn no_arguments_give_no_options() {
            assert_eq!(parse(&[]).unwrap().len(), 0);
        }

        #[test]
        fn a_valued_option_at_the_end_is_refused() {
            let error = parse(&["--work"]).unwrap_err().to_string();
            assert_eq!(error, "--workに値が必要です");
        }

        #[test]
        fn a_value_that_looks_like_an_option_is_refused() {
            let error = parse(&["--work", "--sign"]).unwrap_err().to_string();
            assert_eq!(error, "--workに値が必要です");
        }

        #[test]
        fn an_empty_value_is_refused() {
            let error = parse(&["--work", ""]).unwrap_err().to_string();
            assert_eq!(error, "--workに値が必要です");
        }

        #[test]
        fn an_unknown_option_is_refused() {
            let error = parse(&["--other"]).unwrap_err().to_string();
            assert_eq!(error, "未知のオプションです: --other");
        }

        #[test]
        fn a_repeated_option_is_refused() {
            let error = parse(&["--work", "/a", "--work", "/b"])
                .unwrap_err()
                .to_string();
            assert_eq!(error, "--workが重複しています");
        }

        #[test]
        fn a_repeated_flag_is_refused() {
            let error = parse(&["--sign", "--sign"]).unwrap_err().to_string();
            assert_eq!(error, "--signが重複しています");
        }
    }

    mod pack_options {
        use super::*;

        fn parse(extra: &[&str]) -> Result<PackOptions> {
            let work = work_text();
            let mut args = vec!["--work", work.as_str()];
            args.extend_from_slice(extra);
            PackOptions::parse(&strings(&args))
        }

        fn refused(extra: &[&str]) -> String {
            parse(extra).unwrap_err().to_string()
        }

        #[test]
        fn signing_defaults_to_the_production_package_and_cargo_version() {
            let parsed = parse(&["--sign"]).unwrap();
            assert_eq!(
                parsed,
                PackOptions {
                    work: PathBuf::from(work_text()),
                    sign: true,
                    pack_id: PROD_PACK_ID.into(),
                    version: None,
                    binary: None,
                }
            );
        }

        #[test]
        fn signing_can_use_a_prebuilt_executable() {
            let binary = env::temp_dir().join("plumivox.exe");
            let parsed = parse(&["--sign", "--binary", binary.to_str().unwrap()]).unwrap();
            assert_eq!(parsed.binary, Some(binary));
        }

        #[test]
        fn signing_a_test_package_id_is_refused() {
            assert_eq!(
                refused(&["--sign", "--pack-id", TEST_PACK_ID]),
                "--signは--pack-id・--version（隔離検証用）と併用できません"
            );
        }

        #[test]
        fn signing_an_explicit_version_is_refused() {
            assert_eq!(
                refused(&["--sign", "--version", "9.0.0"]),
                "--signは--pack-id・--version（隔離検証用）と併用できません"
            );
        }

        #[test]
        fn a_pack_id_starting_with_a_digit_is_refused() {
            assert_eq!(
                refused(&["--pack-id", "1bad"]),
                "packIdは英字で始まる英数字にしてください"
            );
        }

        #[test]
        fn a_pack_id_with_a_symbol_is_refused() {
            assert_eq!(
                refused(&["--pack-id", "Bad-Id"]),
                "packIdは英字で始まる英数字にしてください"
            );
        }

        #[test]
        fn a_two_part_version_is_refused() {
            assert_eq!(
                refused(&["--version", "9.0"]),
                "--versionはx.y.zで指定してください"
            );
        }

        #[test]
        fn a_version_with_a_leading_zero_is_refused() {
            assert_eq!(
                refused(&["--version", "09.0.0"]),
                "--versionはx.y.zで指定してください"
            );
        }

        #[test]
        fn a_relative_work_folder_is_refused() {
            let error = PackOptions::parse(&strings(&["--work", "relative"]))
                .unwrap_err()
                .to_string();
            assert_eq!(
                error,
                "--workには親参照を含まない絶対パスを指定してください"
            );
        }

        #[test]
        fn a_missing_work_folder_is_refused() {
            let error = PackOptions::parse(&strings(&["--sign"]))
                .unwrap_err()
                .to_string();
            assert_eq!(error, "--work（空の作業フォルダー）が必要です");
        }

        #[test]
        fn a_test_package_with_a_version_is_a_test_package() {
            let parsed = parse(&["--pack-id", TEST_PACK_ID, "--version", "9.0.1"]).unwrap();
            assert!(parsed.is_test_package());
        }

        #[test]
        fn the_production_package_is_not_a_test_package() {
            assert!(!parse(&[]).unwrap().is_test_package());
        }
    }

    mod package_version {
        use super::*;

        #[test]
        fn the_package_section_version_is_read_not_a_dependency_version() {
            let manifest = "[package]\nname = \"plumivox\"\nversion = \"1.0.14\"\n\n[dependencies]\nfoo = { version = \"9.9.9\" }\n";
            assert_eq!(package_version(manifest).unwrap(), "1.0.14");
        }

        #[test]
        fn a_version_that_is_not_x_y_z_is_refused() {
            let error = package_version("[package]\nversion = \"1.0\"\n")
                .unwrap_err()
                .to_string();
            assert_eq!(error, "Cargo.tomlのversionがx.y.zではありません");
        }

        #[test]
        fn a_version_outside_the_package_section_is_refused() {
            let error = package_version("[dependencies]\nversion = \"1.0.0\"\n")
                .unwrap_err()
                .to_string();
            assert_eq!(error, "Cargo.tomlの[package]のversionを読めません");
        }

        #[test]
        fn the_real_cargo_toml_is_readable() {
            let manifest = fs::read_to_string(root().join("Cargo.toml")).unwrap();
            assert!(package_version(&manifest).is_ok());
        }
    }

    mod velopack_crate_version {
        use super::*;

        #[test]
        fn the_pinned_version_without_the_equals_sign_is_read() {
            let manifest =
                "[dependencies]\nvelopack = { version = \"=1.2.161\", default-features = false }\n";
            assert_eq!(velopack_crate_version(manifest).unwrap(), "1.2.161");
        }

        #[test]
        fn a_missing_dependency_is_refused() {
            let error = velopack_crate_version("[dependencies]\nzip = \"9\"\n")
                .unwrap_err()
                .to_string();
            assert_eq!(error, "Cargo.tomlのvelopack crateの版を読めません");
        }

        #[test]
        fn the_real_cargo_toml_is_readable() {
            let manifest = fs::read_to_string(root().join("Cargo.toml")).unwrap();
            assert!(velopack_crate_version(&manifest).is_ok());
        }
    }

    mod latest_stable_vpk {
        use super::*;

        #[test]
        fn prereleases_are_skipped_even_when_they_are_last() {
            let index = r#"{"versions":["1.2.158","1.2.161","1.3.39-g8d2844f"]}"#;
            assert_eq!(latest_stable_vpk(index).unwrap(), "1.2.161");
        }

        #[test]
        fn only_prereleases_are_refused() {
            let error = latest_stable_vpk(r#"{"versions":["1.3.39-g8d2844f"]}"#)
                .unwrap_err()
                .to_string();
            assert_eq!(error, "NuGetからvpkの最新安定版を解決できません");
        }

        #[test]
        fn text_that_is_not_json_is_refused() {
            assert!(latest_stable_vpk("not json").is_err());
        }
    }

    mod package_pe_names {
        use super::*;

        fn base() -> Vec<String> {
            strings(&[
                "PlumivoxApp.nuspec",
                "lib/app/plumivox.exe",
                "lib/app/Squirrel.exe",
                "lib/app/Plumivox_ExecutionStub.exe",
                "lib/app/sq.version",
            ])
        }

        fn refused(names: &[String]) -> String {
            package_pe_names(names).unwrap_err().to_string()
        }

        #[test]
        fn only_exe_and_dll_names_are_returned() {
            let mut names = base();
            names.push("lib/app/native.DLL".into());
            assert_eq!(
                package_pe_names(&names).unwrap(),
                [
                    "lib/app/plumivox.exe",
                    "lib/app/Squirrel.exe",
                    "lib/app/Plumivox_ExecutionStub.exe",
                    "lib/app/native.DLL"
                ]
            );
        }

        #[test]
        fn names_with_unsafe_elements_are_refused() {
            // src/app_update/trust.rs と同じ例の表。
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
                "lib/app/link.__symlink",
                "lib/app/link.__SYMLINK",
                "lib/app/dir__symlink",
                "lib/app/SQ8B64~1.VER",
                "lib/app/\u{e9}.txt",
                "lib/app/dir/__symlink",
                "x.exlib/a/e",
                "notes/lib/app/x",
                "lib/app/x.exlib/a/e",
                "lib/app/lib/x/y",
                "lib/other/plumivox.exe",
                "xlib/app/x",
                "Squirrel.exe",
                "lib/app/aSquirrel.exe",
                "tools/SQUIRREL.EXE",
                "lib/app/b.nuspec",
                "B.NUSPEC",
                "lib/app/Update_ExecutionStub.exe",
                "Update_ExecutionStub.exe",
            ] {
                let mut names = base();
                names.push(bad.into());
                assert!(package_pe_names(&names).is_err(), "{bad:?}");
            }
            let mut names = base();
            names.push("lib/app/dir/".into());
            package_pe_names(&names).unwrap();
        }

        #[test]
        fn the_manifest_must_appear_exactly_once() {
            assert!(package_pe_names(&base()[1..]).is_err());
            let mut names = base();
            names.push("Other.nuspec".into());
            assert!(package_pe_names(&names).is_err());
        }

        #[test]
        fn a_missing_updater_is_refused() {
            assert_eq!(
                refused(&base()[..2]),
                "nupkgにはlib/app/plumivox.exeとlib/app/Squirrel.exeがちょうど1つずつ必要です"
            );
        }

        #[test]
        fn a_duplicated_main_executable_in_another_case_is_refused() {
            let mut names = base();
            names.push("LIB/APP/PLUMIVOX.EXE".into());
            assert_eq!(
                refused(&names),
                "nupkgにはlib/app/plumivox.exeとlib/app/Squirrel.exeがちょうど1つずつ必要です"
            );
        }

        #[test]
        fn a_parent_reference_is_refused() {
            let mut names = base();
            names.push("lib/../x.exe".into());
            assert_eq!(
                refused(&names),
                "nupkgに許可されない名前があります: lib/../x.exe"
            );
        }

        #[test]
        fn a_backslash_is_refused() {
            let mut names = base();
            names.push("lib\\x.exe".into());
            assert_eq!(
                refused(&names),
                "nupkgに許可されない名前があります: lib\\x.exe"
            );
        }

        #[test]
        fn an_alternate_data_stream_name_is_refused() {
            let mut names = base();
            names.push("lib/app/plumivox.exe:stream".into());
            assert_eq!(
                refused(&names),
                "nupkgに許可されない名前があります: lib/app/plumivox.exe:stream"
            );
        }

        #[test]
        fn an_absolute_name_is_refused() {
            let mut names = base();
            names.push("/lib/x.exe".into());
            assert_eq!(
                refused(&names),
                "nupkgに許可されない名前があります: /lib/x.exe"
            );
        }
    }

    mod contains_bytes {
        use super::*;

        #[test]
        fn the_marker_inside_other_bytes_is_found() {
            assert!(contains_bytes(
                b"xxPLUMIVOX_UPDATE_FEED_DIRyy",
                TEST_BUILD_MARKER
            ));
        }

        #[test]
        fn a_partial_marker_is_not_found() {
            assert!(!contains_bytes(b"PLUMIVOX_UPDATE", TEST_BUILD_MARKER));
        }
    }

    mod require_empty_plain_directory {
        use super::*;

        fn new_directory(label: &str) -> PathBuf {
            // macOS の一時フォルダーは /var → /private/var のリンクを通るため、リンクを解いた実パスを使う。
            #[cfg(not(windows))]
            let base = fs::canonicalize(env::temp_dir()).unwrap();
            #[cfg(windows)]
            let base = env::temp_dir();
            let directory = base.join(format!(
                "velopack-dir-{label}-{}-{}",
                std::process::id(),
                std::time::SystemTime::now()
                    .duration_since(std::time::UNIX_EPOCH)
                    .unwrap()
                    .as_nanos()
            ));
            fs::create_dir(&directory).unwrap();
            directory
        }

        fn refused(path: &Path) -> String {
            require_empty_plain_directory(path).unwrap_err().to_string()
        }

        #[test]
        fn an_empty_folder_outside_the_repository_is_accepted() {
            let directory = new_directory("empty");
            let result = require_empty_plain_directory(&directory);
            fs::remove_dir(&directory).unwrap();
            assert!(result.is_ok());
        }

        #[test]
        fn a_missing_folder_is_refused() {
            let missing = env::temp_dir().join("velopack-dir-missing-never-created");
            assert_eq!(
                refused(&missing),
                "作業フォルダーは既存の空フォルダーにしてください"
            );
        }

        #[test]
        fn a_folder_with_a_file_is_refused() {
            let directory = new_directory("filled");
            fs::write(directory.join("keep.txt"), b"x").unwrap();
            let error = refused(&directory);
            fs::remove_dir_all(&directory).unwrap();
            assert_eq!(error, "作業フォルダーは既存の空フォルダーにしてください");
        }

        #[test]
        fn a_file_instead_of_a_folder_is_refused() {
            let directory = new_directory("file");
            let file = directory.join("plain.txt");
            fs::write(&file, b"x").unwrap();
            let error = refused(&file);
            fs::remove_dir_all(&directory).unwrap();
            assert_eq!(error, "作業フォルダーは既存の空フォルダーにしてください");
        }

        #[test]
        fn an_empty_folder_inside_the_repository_is_refused() {
            let directory = root()
                .join("target")
                .join(format!("velopack-dir-inside-{}", std::process::id()));
            fs::create_dir_all(&directory).unwrap();
            let error = refused(&directory);
            fs::remove_dir(&directory).unwrap();
            assert_eq!(error, "作業フォルダーはリポジトリの外にしてください");
        }

        #[cfg(windows)]
        #[test]
        fn a_folder_inside_the_repository_written_in_another_case_is_refused() {
            let name = format!("velopack-dir-case-{}", std::process::id());
            let directory = root().join("target").join(name);
            fs::create_dir_all(&directory).unwrap();
            let other = directory
                .to_str()
                .unwrap()
                .to_uppercase()
                .replace('\\', "/");
            let error = refused(Path::new(&other));
            fs::remove_dir(&directory).unwrap();
            assert_eq!(error, "作業フォルダーはリポジトリの外にしてください");
        }
    }

    mod order {
        use super::*;

        #[test]
        fn the_releases_manifest_goes_last() {
            assert_eq!(order("releases.win.json"), 3);
        }

        #[test]
        fn the_legacy_releases_list_goes_before_the_manifest() {
            assert_eq!(order("RELEASES"), 2);
        }

        #[test]
        fn the_assets_manifest_goes_before_the_legacy_list() {
            assert_eq!(order("assets.win.json"), 1);
        }

        #[test]
        fn other_files_go_first() {
            assert_eq!(order("PlumivoxApp-1.0.15-full.nupkg"), 0);
        }
    }

    mod plan_uploads {
        use super::*;

        fn names() -> Vec<String> {
            strings(&[
                "releases.win.json",
                "RELEASES",
                "assets.win.json",
                "PlumivoxApp-win-Setup.exe",
                "PlumivoxApp-1.0.15-win-Setup.exe",
                "PlumivoxApp-1.0.15-full.nupkg",
            ])
        }

        fn plan(names: &[String]) -> Vec<Upload> {
            plan_uploads(names, "win", PROD_PACK_ID).unwrap()
        }

        fn refused(names: &[String]) -> String {
            plan_uploads(names, "win", PROD_PACK_ID)
                .unwrap_err()
                .to_string()
        }

        #[test]
        fn versioned_objects_come_first_and_the_manifest_last() {
            let plan = plan(&names());
            let order: Vec<_> = plan.iter().map(|upload| upload.name.as_str()).collect();
            assert_eq!(
                order,
                [
                    "PlumivoxApp-1.0.15-full.nupkg",
                    "PlumivoxApp-1.0.15-win-Setup.exe",
                    "PlumivoxApp-win-Setup.exe",
                    "assets.win.json",
                    "RELEASES",
                    "releases.win.json"
                ]
            );
        }

        #[test]
        fn only_versioned_names_are_immutable() {
            let plan = plan(&names());
            let immutable: Vec<_> = plan.iter().map(|upload| upload.immutable).collect();
            assert_eq!(immutable, [true, true, false, false, false, false]);
        }

        #[test]
        fn a_versioned_nupkg_is_cached_forever() {
            let plan = plan(&names());
            assert_eq!(
                (plan[0].content_type, plan[0].cache_control),
                (
                    "application/octet-stream",
                    "public, max-age=31536000, immutable"
                )
            );
        }

        #[test]
        fn an_executable_is_a_portable_executable() {
            let plan = plan(&names());
            assert_eq!(
                plan[2].content_type,
                "application/vnd.microsoft.portable-executable"
            );
        }

        #[test]
        fn the_legacy_list_is_plain_text() {
            let plan = plan(&names());
            assert_eq!(plan[4].content_type, "text/plain; charset=utf-8");
        }

        #[test]
        fn a_missing_manifest_is_refused() {
            let without_manifest = names()[1..].to_vec();
            assert_eq!(refused(&without_manifest), "releases.win.jsonがありません");
        }

        #[test]
        fn a_missing_full_nupkg_is_refused() {
            assert_eq!(
                refused(&strings(&["releases.win.json"])),
                "full nupkgがありません"
            );
        }

        #[test]
        fn a_full_nupkg_of_another_package_is_refused() {
            let names = strings(&["releases.win.json", "Other-1.0.15-full.nupkg"]);
            assert_eq!(refused(&names), "full nupkgがありません");
        }

        #[test]
        fn a_name_with_a_path_separator_is_refused() {
            let mut names = names();
            names.push("../x".into());
            assert_eq!(refused(&names), "公開できない名前です: ../x");
        }

        #[test]
        fn a_hidden_name_is_refused() {
            let mut names = names();
            names.push(".secret".into());
            assert_eq!(refused(&names), "公開できない名前です: .secret");
        }

        #[test]
        fn an_empty_name_is_refused() {
            let mut names = names();
            names.push(String::new());
            assert_eq!(refused(&names), "公開できない名前です: ");
        }
    }

    fn fixture_directory(files: &[(&str, &[u8])]) -> PathBuf {
        let directory = env::temp_dir().join(format!(
            "velopack-publish-{}-{}",
            std::process::id(),
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .unwrap()
                .as_nanos()
        ));
        fs::create_dir(&directory).unwrap();
        for (name, bytes) in files {
            fs::write(directory.join(name), bytes).unwrap();
        }
        directory
    }

    /// 実 curl と偽の S3 サーバーで、条件付き作成・置き換え・読み直し・順序を確かめる。
    mod publish_uploads {
        use super::*;

        const NUPKG: &[u8] = b"nupkg bytes";
        const MANIFEST: &[u8] = b"{\"Assets\":[]}";

        /// 偽サーバーの応答を並べて公開し、結果・受けた要求（小文字化）・生の要求を返す。
        fn publish_with(
            responses: Vec<(&'static str, Vec<u8>)>,
            skip_nupkg: bool,
        ) -> (Result, Vec<String>, Vec<Vec<u8>>) {
            let directory = fixture_directory(&[
                ("PlumivoxApp-1.0.15-full.nupkg", NUPKG),
                ("releases.win.json", MANIFEST),
            ]);
            let uploads = plan_uploads(
                &strings(&["PlumivoxApp-1.0.15-full.nupkg", "releases.win.json"]),
                "win",
                PROD_PACK_ID,
            )
            .unwrap();
            let planned = if skip_nupkg {
                &uploads[1..]
            } else {
                &uploads[..]
            };
            let (store, handle) = crate::r2::tests::server(responses);
            let result = publish_uploads(&store, &directory, planned);
            let requests = handle.join().unwrap();
            fs::remove_dir_all(directory).unwrap();
            let text = requests
                .iter()
                .map(|request| String::from_utf8_lossy(request).to_lowercase())
                .collect();
            (result, text, requests)
        }

        #[test]
        fn a_fresh_publish_creates_the_version_and_replaces_the_manifest() {
            let (result, text, requests) = publish_with(
                vec![
                    ("200 OK", vec![]),
                    ("200 OK", NUPKG.to_vec()),
                    ("200 OK", vec![]),
                    ("200 OK", MANIFEST.to_vec()),
                ],
                false,
            );
            assert!(result.is_ok(), "{result:?}");
            // 版付きは無いときだけ作り、恒久キャッシュにして、直後に読み直す。
            assert!(text[0].starts_with("put /velopack/plumivoxapp-1.0.15-full.nupkg "));
            assert!(text[0].contains("if-none-match: *"));
            assert!(text[0].contains("cache-control: public, max-age=31536000, immutable"));
            assert!(text[1].starts_with("get /velopack/plumivoxapp-1.0.15-full.nupkg "));
            // 一覧は条件なしで置き換え、毎回の再検証を指示し、内容はそのまま送る。
            assert!(text[2].starts_with("put /velopack/releases.win.json "));
            assert!(!text[2].contains("if-none-match"));
            assert!(text[2].contains("content-type: application/json"));
            assert!(text[2].contains("cache-control: no-cache, must-revalidate"));
            assert!(requests[2].ends_with(MANIFEST));
        }

        #[test]
        fn an_existing_object_with_the_same_bytes_is_a_success() {
            let (result, _, _) = publish_with(
                vec![
                    ("412 Precondition Failed", vec![]),
                    ("200 OK", NUPKG.to_vec()),
                    ("200 OK", vec![]),
                    ("200 OK", MANIFEST.to_vec()),
                ],
                false,
            );
            assert!(result.is_ok());
        }

        #[test]
        fn an_existing_object_with_other_bytes_is_refused() {
            let (result, _, requests) = publish_with(
                vec![
                    ("412 Precondition Failed", vec![]),
                    ("200 OK", b"other bytes".to_vec()),
                ],
                false,
            );
            assert_eq!(
                result.unwrap_err().to_string(),
                "velopack/PlumivoxApp-1.0.15-full.nupkgは既に別の内容で公開されています（上書きしません）"
            );
            // 拒否した後は一覧を置かない。
            assert_eq!(requests.len(), 2);
        }

        #[test]
        fn a_longer_existing_object_is_refused_as_other_bytes() {
            let (result, _, _) = publish_with(
                vec![
                    ("412 Precondition Failed", vec![]),
                    ("200 OK", [NUPKG, b" and more"].concat()),
                ],
                false,
            );
            assert_eq!(
                result.unwrap_err().to_string(),
                "velopack/PlumivoxApp-1.0.15-full.nupkgは既に別の内容で公開されています（上書きしません）"
            );
        }

        #[test]
        fn server_errors_are_retried() {
            let (result, _, _) = publish_with(
                vec![
                    ("500 Internal Server Error", vec![]),
                    ("200 OK", vec![]),
                    ("503 Service Unavailable", vec![]),
                    ("200 OK", MANIFEST.to_vec()),
                ],
                true,
            );
            // skip_nupkg なので対象は一覧だけ: PUT 500→200、読み直し 503→200。
            assert!(result.is_ok(), "{result:?}");
        }

        #[test]
        fn a_lost_put_response_followed_by_412_is_a_success_when_the_bytes_match() {
            let (result, text, _) = publish_with(
                vec![
                    ("", vec![]),
                    ("412 Precondition Failed", vec![]),
                    ("200 OK", NUPKG.to_vec()),
                    ("200 OK", vec![]),
                    ("200 OK", MANIFEST.to_vec()),
                ],
                false,
            );
            assert!(result.is_ok(), "{result:?}");
            assert_eq!(text.len(), 5);
        }

        #[test]
        fn a_server_error_is_tried_three_times_in_total() {
            let failure = || ("500 Internal Server Error", vec![]);
            let (result, text, _) = publish_with(vec![failure(), failure(), failure()], true);
            assert_eq!((result.is_err(), text.len()), (true, 3));
        }

        #[test]
        fn a_client_error_is_not_retried() {
            let (result, text, _) = publish_with(vec![("403 Forbidden", vec![])], true);
            assert_eq!((result.is_err(), text.len()), (true, 1));
        }

        #[test]
        fn bytes_that_differ_after_a_normal_put_are_refused() {
            let (result, _, _) = publish_with(
                vec![("200 OK", vec![]), ("200 OK", b"other bytes".to_vec())],
                false,
            );
            assert_eq!(
                result.unwrap_err().to_string(),
                "velopack/PlumivoxApp-1.0.15-full.nupkgの保存内容が一致しません"
            );
        }

        #[test]
        fn a_precondition_failure_on_a_replaced_name_is_refused() {
            let (result, _, _) = publish_with(vec![("412 Precondition Failed", vec![])], true);
            assert!(result.is_err());
        }
    }

    mod publish_options {
        use super::*;

        fn parse(extra: &[&str]) -> PublishOptions {
            let packages = work_text();
            let mut args = vec!["--packages", packages.as_str()];
            args.extend(extra);
            PublishOptions::parse(&strings(&args)).unwrap()
        }

        #[test]
        fn an_older_version_is_refused_by_default() {
            assert!(!parse(&[]).allow_older);
        }

        #[test]
        fn the_flag_allows_an_older_version() {
            assert!(parse(&["--allow-older"]).allow_older);
        }
    }

    mod publish {
        use super::*;

        fn dry_run(files: &[(&str, &[u8])]) -> Result {
            let directory = fixture_directory(files);
            let result = publish(&PublishOptions {
                packages: directory.clone(),
                channel: "win".into(),
                pack_id: PROD_PACK_ID.into(),
                dry_run: true,
                allow_older: false,
            });
            fs::remove_dir_all(directory).unwrap();
            result
        }

        #[test]
        fn a_dry_run_over_a_complete_folder_succeeds() {
            let result = dry_run(&[
                ("PlumivoxApp-1.0.15-full.nupkg", b"x"),
                ("releases.win.json", b"{}"),
            ]);
            assert!(result.is_ok());
        }

        #[test]
        fn a_dry_run_without_the_manifest_is_refused() {
            let result = dry_run(&[("PlumivoxApp-1.0.15-full.nupkg", b"x")]);
            assert_eq!(
                result.unwrap_err().to_string(),
                "releases.win.jsonがありません"
            );
        }
    }
}
