mod ci;
mod r2;
// Setup（Velopack）の梱包・公開・隔離E2E（velopack-pack / velopack-publish / test-setup-velopack-e2e）。
mod velopack;
#[cfg(windows)]
mod windows_signing;

use serde_json::Value;
use std::{
    collections::BTreeMap,
    env,
    error::Error,
    fs,
    io::{BufRead, BufReader, Write},
    path::{Path, PathBuf},
    process::{Command, Stdio},
};
type Result<T = ()> = std::result::Result<T, Box<dyn Error>>;

fn root() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR"))
        .parent()
        .unwrap()
        .into()
}
fn cargo() -> String {
    env::var("CARGO").unwrap_or_else(|_| "cargo".into())
}
/// Windowsでは子プロセスのコンソール窓（CREATE_NO_WINDOW）を作らせない。
/// 署名やビルドの子プロセスが連続して窓を点滅させるのを防ぐ。標準入出力は継承される。
fn quiet(command: &mut Command) -> &mut Command {
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        command.creation_flags(0x0800_0000);
    }
    command
}
fn run(command: &mut Command) -> Result {
    let status = quiet(command).current_dir(root()).status()?;
    if !status.success() {
        return Err(format!("Command failed: {command:?} ({status})").into());
    }
    Ok(())
}
fn cargo_run(args: &[&str]) -> Result {
    run(Command::new(cargo()).args(args))
}
// 出力先やtarget tripleを推測せず、このCargo呼出しが返した実行物だけを使う。
#[derive(Default)]
struct BuildArtifacts(BTreeMap<String, PathBuf>);

impl BuildArtifacts {
    /// 通常の`bin`と、`tests/`の統合テスト（`test`）の実行ファイルを記録する。`bin`・`lib`の単体テストは対象外。
    fn record(&mut self, message: &Value, package: &str, names: &[&str]) -> Result {
        let wanted = if message["profile"]["test"] == true {
            "test"
        } else {
            "bin"
        };
        if message["reason"] != "compiler-artifact"
            || message["package_id"] != package
            || !message["target"]["kind"]
                .as_array()
                .is_some_and(|kinds| kinds.iter().any(|kind| kind == wanted))
        {
            return Ok(());
        }
        let Some(name) = message["target"]["name"].as_str() else {
            return Ok(());
        };
        if !names.contains(&name) {
            return Ok(());
        }
        let Some(executable) = message["executable"].as_str() else {
            return Ok(());
        };
        let path = PathBuf::from(executable);
        if let Some(previous) = self.0.get(name)
            && previous != &path
        {
            return Err(format!("Cargo returned multiple executables for {name}").into());
        }
        self.0.insert(name.into(), path);
        Ok(())
    }

    fn executable(&self, name: &str) -> Result<&Path> {
        self.0
            .get(name)
            .map(PathBuf::as_path)
            .ok_or_else(|| format!("Cargo did not return an executable for {name}").into())
    }
}

fn read_build_messages(
    mut reader: impl BufRead,
    mut output: impl Write,
    package: &str,
    names: &[&str],
) -> Result<BuildArtifacts> {
    let mut artifacts = BuildArtifacts::default();
    let mut artifact_error = None;
    let mut line = Vec::new();
    loop {
        line.clear();
        if reader.read_until(b'\n', &mut line)? == 0 {
            break;
        }
        // proc macroなどの通常出力はJSONやUTF-8とは限らない。
        let message = line
            .starts_with(b"{")
            .then(|| serde_json::from_slice::<Value>(&line).ok())
            .flatten();
        let Some(message) = message else {
            // Windowsコンソールのstdoutは有効なUTF-8だけを受け付ける。
            output.write_all(String::from_utf8_lossy(&line).as_bytes())?;
            continue;
        };
        match message["reason"].as_str() {
            Some("compiler-artifact") => {
                if artifact_error.is_none()
                    && let Err(error) = artifacts.record(&message, package, names)
                {
                    // 最後まで読み、後続の通常出力とCargoの終了待ちを維持する。
                    artifact_error = Some(error);
                }
            }
            Some("build-script-executed" | "build-finished") => {}
            _ => output.write_all(&line)?,
        }
    }
    if let Some(error) = artifact_error {
        return Err(error);
    }
    Ok(artifacts)
}

fn cargo_build(args: &[&str], names: &[&str]) -> Result<BuildArtifacts> {
    cargo_build_package("Cargo.toml", args, names, &[])
}

fn cargo_build_package(
    manifest_path: &str,
    args: &[&str],
    names: &[&str],
    environment: &[(&str, &str)],
) -> Result<BuildArtifacts> {
    let mut metadata_command = Command::new(cargo());
    metadata_command
        .current_dir(root())
        .args(["metadata", "--locked", "--no-deps", "--format-version", "1"])
        .stderr(Stdio::inherit());
    quiet(&mut metadata_command);
    let metadata = metadata_command.output()?;
    if !metadata.status.success() {
        return Err(format!("Command failed: {metadata_command:?} ({})", metadata.status).into());
    }
    let metadata: Value = serde_json::from_slice(&metadata.stdout)?;
    let manifest = root().join(manifest_path).canonicalize()?;
    let package = metadata["packages"]
        .as_array()
        .and_then(|packages| {
            packages.iter().find(|package| {
                package["manifest_path"].as_str().is_some_and(|path| {
                    Path::new(path).canonicalize().ok().as_ref() == Some(&manifest)
                })
            })
        })
        .and_then(|package| package["id"].as_str())
        .ok_or("Cargo metadata did not identify the requested package")?;
    let mut command = Command::new(cargo());
    command
        .current_dir(root())
        .args(args)
        .envs(environment.iter().copied())
        // Cargo自身に診断を描画させ、stderr・カラー設定を維持する。
        .arg("--message-format=json-render-diagnostics")
        .stdout(Stdio::piped())
        .stderr(Stdio::inherit());
    quiet(&mut command);
    let mut child = command.spawn()?;
    let parsed = read_build_messages(
        BufReader::new(child.stdout.take().unwrap()),
        std::io::stdout(),
        package,
        names,
    );
    let status = child.wait()?;
    if !status.success() {
        return Err(format!("Command failed: {command:?} ({status})").into());
    }
    let artifacts = parsed?;
    for name in names {
        artifacts.executable(name)?;
    }
    Ok(artifacts)
}

fn release_build_args(windows_env: Option<&str>) -> Result<Vec<&'static str>> {
    let mut args = vec!["build", "--locked", "--release", "--bin", "plumivox"];
    if let Some(windows_env) = windows_env {
        let target = match windows_env {
            "msvc" => "x86_64-pc-windows-msvc",
            "gnu" => "x86_64-pc-windows-gnu",
            "gnullvm" => "x86_64-pc-windows-gnullvm",
            _ => return Err("Windows配布ビルドはMSVCまたはGNU環境で実行してください".into()),
        };
        // 配布物の契約はx64。既定targetによる32-bit等の混入を防ぐ。
        args.extend(["--target", target]);
    }
    Ok(args)
}

fn build(sign_windows: bool) -> Result {
    if !cfg!(any(windows, target_os = "macos")) {
        return Err("配布ビルドの対象はWindowsとmacOSです".into());
    }
    fs::create_dir_all(root().join("dist"))?;
    let output = root()
        .join("dist")
        .join(format!("plumivox{}", env::consts::EXE_SUFFIX));
    let windows_env = cfg!(windows).then_some(if cfg!(target_env = "msvc") {
        "msvc"
    } else if cfg!(all(target_env = "gnu", target_abi = "llvm")) {
        "gnullvm"
    } else if cfg!(target_env = "gnu") {
        "gnu"
    } else {
        "unsupported"
    });
    let mut args = release_build_args(windows_env)?;
    if cfg!(target_os = "macos") {
        args.extend(["--target", "aarch64-apple-darwin"]);
    }
    let artifacts = cargo_build(&args, &["plumivox"])?;
    #[cfg(windows)]
    if sign_windows {
        // 検証完了まで既存の配布物を上書きしない。
        windows_signing::sign(artifacts.executable("plumivox")?)?;
    } else {
        println!("Windows: signing skipped (CI preparation artifact)");
    }
    #[cfg(not(windows))]
    let _ = sign_windows;
    fs::copy(artifacts.executable("plumivox")?, &output)?;
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        fs::set_permissions(&output, fs::Permissions::from_mode(0o755))?;
    }
    if cfg!(target_os = "macos") {
        run(Command::new("/usr/bin/codesign")
            .args(["--force", "--sign", "-"])
            .arg(&output))?;
    }
    licenses()?;
    println!("Native distribution: {}", output.display());
    Ok(())
}

fn check() -> Result {
    cargo_run(&["fmt", "--all", "--", "--check"])?;
    // update-feed-test も付け、Setup（Velopack）E2E 用のスタブ・テスト用の分岐も型検査する。
    cargo_run(&[
        "check",
        "--locked",
        "--workspace",
        "--all-targets",
        "--features",
        "test-fixture,update-feed-test",
    ])?;
    for file in [
        "plugin.json",
        "mcp.json",
        ".agents/plugins/marketplace.json",
    ] {
        serde_json::from_slice::<Value>(&fs::read(root().join(file))?)?;
    }
    fs::read(root().join("skills/setup-plumivox/SKILL.md"))?;
    cargo_run(&["test", "--locked", "--package", "xtask"])?;
    println!("Rust・配布資材・3設定ファイル 合格");
    Ok(())
}

fn normalize_license_newlines(text: &str) -> String {
    text.replace("\r\n", "\n")
}

fn licenses() -> Result {
    let output = quiet(&mut Command::new(cargo()))
        .args(["metadata", "--locked", "--format-version", "1"])
        .current_dir(root())
        .stderr(Stdio::inherit())
        .output()?;
    if !output.status.success() {
        return Err("Cargo metadata unavailable".into());
    }
    let metadata: Value = serde_json::from_slice(&output.stdout)?;
    let mut packages = metadata["packages"]
        .as_array()
        .ok_or("metadata packages missing")?
        .iter()
        .filter(|p| p["name"] != "plumivox" && p["name"] != "xtask")
        .collect::<Vec<_>>();
    packages.sort_by_key(|p| {
        (
            p["name"].as_str().unwrap_or(""),
            p["version"].as_str().unwrap_or(""),
        )
    });
    let mut sections =
        vec!["Plumivox native dependency licenses\nGenerated from Cargo.lock.".to_string()];
    let pattern = regex::Regex::new(r"(?i)^(LICENSE|LICENCE|COPYING|NOTICE)([._-]|$)")?;
    for package in packages {
        let directory = Path::new(
            package["manifest_path"]
                .as_str()
                .ok_or("manifest path missing")?,
        )
        .parent()
        .unwrap();
        let mut names = fs::read_dir(directory)?
            .map(|e| e.map(|e| e.file_name().to_string_lossy().into_owned()))
            .collect::<std::io::Result<Vec<_>>>()?
            .into_iter()
            .filter(|n| pattern.is_match(n))
            .collect::<Vec<_>>();
        if let Some(name) = package["license_file"].as_str()
            && !names.iter().any(|n| n == name)
        {
            names.push(name.into());
        }
        names.sort();
        let mut texts = Vec::new();
        for name in names {
            let path = directory.join(&name);
            if path.is_file() {
                texts.push(format!("{name}\n{}", fs::read_to_string(path)?));
            }
        }
        sections.push(format!(
            "{} {} ({})\n{}",
            package["name"].as_str().unwrap(),
            package["version"].as_str().unwrap(),
            package["license"].as_str().unwrap_or("see license file"),
            texts.join("\n\n")
        ));
    }
    sections.push(format!(
        "emoji-regex 11.0.0 (MIT)\n{}",
        normalize_license_newlines(&fs::read_to_string(
            root().join("third-party/emoji-regex/LICENSE-MIT.txt")
        )?)
    ));
    fs::create_dir_all(root().join("dist"))?;
    let text =
        sections.join("\n\n============================================================\n\n");
    let text = regex::Regex::new(r"(?m)[ \t]+\r?$")?.replace_all(&text, "");
    fs::write(
        root().join("dist/THIRD-PARTY-LICENSES.txt"),
        text.as_bytes(),
    )?;
    Ok(())
}

fn e2e(command: &str) -> Result {
    if command == "test-e2e" && env::var_os("PLUMIVOX_E2E_CASE").is_some_and(|s| !s.is_empty()) {
        return Err("全件検証ではPLUMIVOX_E2E_CASEを未設定にしてください".into());
    }
    if command == "test-setup-e2e" && !cfg!(any(windows, target_os = "macos")) {
        return Err("PCセットアップE2EはWindowsまたはmacOSで実行してください".into());
    }
    // 未知の test-* は、数分かかる fixture ビルドと lib テストの前に拒否する。
    let targets: &[&str] = match command {
        "test-e2e" => &[
            "native_e2e",
            "browser_cdp_loopback",
            "browser_e2e",
            "browser_host",
            "browser_post_flow",
            "setup_e2e",
        ],
        "test-setup-e2e" => &["setup_e2e"],
        _ => return Err("unknown E2E command".into()),
    };
    let artifacts = cargo_build(
        &[
            "build",
            "--locked",
            "--features",
            "test-fixture",
            "--bin",
            "plumivox-fixture",
            "--bin",
            "plumivox",
        ],
        &["plumivox-fixture", "plumivox"],
    )?;
    let targets: Vec<&str> = targets
        .iter()
        .copied()
        .filter(|target| {
            let supported = *target != "setup_e2e" || cfg!(any(windows, target_os = "macos"));
            if !supported {
                println!("PCセットアップE2E未実行: 対象OS外");
            }
            supported
        })
        .collect();
    // テストを1回のCargo呼出しでまとめてビルドし、実行中のコンパイルで時間に敏感なケースを遅らせない。
    let mut build = vec!["test", "--no-run", "--locked", "--features", "test-fixture"];
    for target in &targets {
        build.extend(["--test", *target]);
    }
    let tests = cargo_build(&build, &targets)?;
    let tests = targets
        .into_iter()
        .map(|target| Ok((target, tests.executable(target)?)))
        .collect::<Result<Vec<_>>>()?;
    let mut lib = vec!["test", "--locked", "--lib"];
    if cfg!(target_os = "macos") {
        lib.extend(["--features", "test-fixture"]);
    }
    if command == "test-e2e" {
        cargo_run(&[lib.as_slice(), &["--no-run"]].concat())?;
    }
    let fixture = artifacts.executable("plumivox-fixture")?;
    let binary = artifacts.executable("plumivox")?;
    // Cargoを介さず直接起動する。macOSの`cargo test`は、再ビルドが不要でも`target/debug`のbinを消して置き直すため、
    // 並行して動くケースの起動と重なると失敗する。
    let test = |executable: &Path| {
        run(Command::new(executable)
            .arg("--nocapture")
            .env("PLUMIVOX_NATIVE_FIXTURE", fixture)
            .env("PLUMIVOX_NATIVE_BINARY", binary))
    };
    // 待ち時間の長い browser_e2e は、残りの全テスト（1つずつ順に実行）と並行して流す。
    let (long, rest): (Vec<_>, Vec<_>) = tests
        .into_iter()
        .partition(|(target, _)| *target == "browser_e2e");
    std::thread::scope(|scope| {
        let long = scope.spawn(|| -> std::result::Result<(), String> {
            for (_, executable) in long {
                test(executable).map_err(|error| error.to_string())?;
            }
            Ok(())
        });
        let rest = (|| -> Result {
            if command == "test-e2e" {
                cargo_run(&lib)?;
            }
            for (target, executable) in rest {
                println!("== {target}");
                test(executable)?;
            }
            Ok(())
        })();
        // 片方が失敗しても、もう片方の結果を出してから失敗にする。
        let long = long
            .join()
            .map_err(|_| "browser_e2eの実行が異常終了しました")?;
        rest?;
        Ok(long?)
    })
}

fn main() -> Result {
    let args = env::args().skip(1).collect::<Vec<_>>();
    if matches!(
        args.first().map(String::as_str),
        Some("artifact-upload" | "artifact-download")
    ) {
        return r2::execute(&args);
    }
    if matches!(
        args.first().map(String::as_str),
        Some("velopack-pack" | "velopack-publish" | "test-setup-velopack-e2e")
    ) {
        return velopack::execute(&args);
    }
    match args.first().map(String::as_str) {
        Some("build") if args.len() == 1 => build(true),
        Some("build-unsigned") if args.len() == 1 => build(false),
        Some("check") => check(),
        Some("licenses") => licenses(),
        Some(command) if command.starts_with("ci-") => ci::execute(command),
        Some(command) if command.starts_with("test-") => e2e(command),
        _ => Err(USAGE.into()),
    }
}

/// 引数なし・不明なコマンドで示す一覧。main の分岐と r2・ci の入口を合わせて載せる。
const USAGE: &str = "cargo xtask build | build-unsigned | check | licenses | test-e2e | test-setup-e2e | test-setup-velopack-e2e | velopack-pack --work <dir> [--sign] [--binary <exe>] [--pack-id <id> --version <x.y.z>] | velopack-publish --packages <dir> [--channel win] [--dry-run] [--allow-older] | artifact-upload | artifact-download | ci-<command>";

#[cfg(test)]
mod artifact_tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn license_text_is_independent_of_checkout_newlines() {
        assert_eq!(
            normalize_license_newlines("first\r\nsecond\r\n"),
            normalize_license_newlines("first\nsecond\n")
        );
    }

    fn artifact(name: &str, executable: &str) -> Value {
        // Cargoのcompiler-artifact形式。freshでも実行物が通知される。
        serde_json::from_str(&format!(
            r#"{{"reason":"compiler-artifact","package_id":"path+file:///repo#plumivox@1.0.7","target":{{"kind":["bin"],"name":"{name}"}},"profile":{{"test":false}},"filenames":[],"executable":{},"fresh":true}}"#,
            serde_json::to_string(executable).unwrap()
        ))
        .unwrap()
    }

    const PACKAGE: &str = "path+file:///repo#plumivox@1.0.7";
    const NAMES: &[&str] = &["plumivox", "plumivox-fixture"];

    mod release_build_args {
        use super::*;

        fn windows_args(target: &str) -> Vec<String> {
            [
                "build",
                "--locked",
                "--release",
                "--bin",
                "plumivox",
                "--target",
                target,
            ]
            .map(String::from)
            .to_vec()
        }

        #[test]
        fn msvc_selects_the_x64_msvc_target() {
            let args = release_build_args(Some("msvc")).unwrap();
            assert_eq!(args, windows_args("x86_64-pc-windows-msvc"));
        }

        #[test]
        fn gnu_selects_the_x64_gnu_target() {
            let args = release_build_args(Some("gnu")).unwrap();
            assert_eq!(args, windows_args("x86_64-pc-windows-gnu"));
        }

        #[test]
        fn gnullvm_selects_the_x64_gnullvm_target() {
            let args = release_build_args(Some("gnullvm")).unwrap();
            assert_eq!(args, windows_args("x86_64-pc-windows-gnullvm"));
        }

        #[test]
        fn an_unsupported_abi_is_refused() {
            assert!(release_build_args(Some("unsupported")).is_err());
        }

        #[test]
        fn without_an_abi_no_target_is_selected() {
            assert_eq!(
                release_build_args(None).unwrap(),
                ["build", "--locked", "--release", "--bin", "plumivox"]
            );
        }
    }

    mod read_build_messages {
        use super::*;

        const ORDINARY: &[u8] = b"plain output\r\n{not json}\n{\xff}\n\xff\n{\"tool\":true}\n{\"reason\":\"unknown-cargo-message\"}\n";

        fn ordinary_json() -> Value {
            // json-render-diagnosticsでは実際の診断はCargoがstderrへ描画する。
            // 同名reasonを持つ通常JSON出力を手動の診断と誤認しない。
            json!({"reason":"compiler-message", "message":{"rendered":"ordinary JSON data"}})
        }

        /// 通常出力・成果物・通常のJSON・終了通知・改行の無い末尾を混ぜた入力を読む。
        fn read_mixed() -> (BuildArtifacts, Vec<u8>) {
            let mut stream = ORDINARY.to_vec();
            for message in [
                artifact("plumivox", "actual/x64/release/plumivox.exe"),
                artifact("plumivox-fixture", "actual/x64/debug/plumivox-fixture.exe"),
                ordinary_json(),
                json!({"reason":"build-script-executed", "package_id":PACKAGE}),
                json!({"reason":"build-finished", "success":true}),
            ] {
                stream.extend(serde_json::to_vec(&message).unwrap());
                stream.push(b'\n');
            }
            // 最後の改行がなくても通常出力を失わない。
            stream.extend(b"{trailing output");
            let mut output = Vec::new();
            let artifacts = read_build_messages(&stream[..], &mut output, PACKAGE, NAMES).unwrap();
            (artifacts, output)
        }

        fn read_ambiguous() -> (bool, u64, u64, Vec<u8>) {
            let mut stream = Vec::new();
            for message in [
                artifact("plumivox", "first/plumivox"),
                artifact("plumivox", "second/plumivox"),
                json!({"late":"ordinary output"}),
            ] {
                stream.extend(serde_json::to_vec(&message).unwrap());
                stream.push(b'\n');
            }
            stream.extend(b"late non-JSON stdout\n");
            let mut output = Vec::new();
            let mut cursor = std::io::Cursor::new(&stream);
            let failed = read_build_messages(&mut cursor, &mut output, PACKAGE, NAMES).is_err();
            (failed, cursor.position(), stream.len() as u64, output)
        }

        #[test]
        fn ordinary_output_is_written_through_as_utf8_without_artifacts_or_notices() {
            let (_, output) = read_mixed();
            let mut expected = String::from_utf8_lossy(ORDINARY).as_bytes().to_vec();
            expected.extend(serde_json::to_vec(&ordinary_json()).unwrap());
            expected.extend(b"\n{trailing output");
            assert_eq!(output, expected);
        }

        #[test]
        fn the_main_executable_is_taken_from_the_artifact_message() {
            let (artifacts, _) = read_mixed();
            assert_eq!(
                artifacts.executable("plumivox").unwrap(),
                Path::new("actual/x64/release/plumivox.exe")
            );
        }

        #[test]
        fn the_fixture_executable_is_taken_from_the_artifact_message() {
            let (artifacts, _) = read_mixed();
            assert_eq!(
                artifacts.executable("plumivox-fixture").unwrap(),
                Path::new("actual/x64/debug/plumivox-fixture.exe")
            );
        }

        #[test]
        fn ambiguous_artifacts_are_an_error() {
            let (failed, _, _, _) = read_ambiguous();
            assert!(failed);
        }

        #[test]
        fn all_input_is_read_after_ambiguous_artifacts() {
            let (_, position, length, _) = read_ambiguous();
            assert_eq!(position, length);
        }

        #[test]
        fn output_after_ambiguous_artifacts_is_still_written() {
            let (_, _, _, output) = read_ambiguous();
            assert_eq!(
                output,
                b"{\"late\":\"ordinary output\"}\nlate non-JSON stdout\n"
            );
        }
    }

    mod record {
        use super::*;

        fn recorded(message: &Value) -> BuildArtifacts {
            let mut artifacts = BuildArtifacts::default();
            artifacts.record(message, PACKAGE, NAMES).unwrap();
            artifacts
        }

        fn base() -> Value {
            artifact("plumivox", "old-target/release/plumivox")
        }

        #[test]
        fn a_binary_of_the_package_is_recorded() {
            let artifacts = recorded(&base());
            assert_eq!(
                artifacts.executable("plumivox").unwrap(),
                Path::new("old-target/release/plumivox")
            );
        }

        #[test]
        fn another_package_is_ignored() {
            let mut message = base();
            message["package_id"] = json!("registry+https://example.invalid#plumivox@1.0.7");
            assert!(recorded(&message).executable("plumivox").is_err());
        }

        #[test]
        fn a_test_harness_is_ignored() {
            let mut message = base();
            message["profile"]["test"] = json!(true);
            assert!(recorded(&message).executable("plumivox").is_err());
        }

        #[test]
        fn an_integration_test_is_recorded() {
            let mut message = base();
            message["target"]["kind"] = json!(["test"]);
            message["profile"]["test"] = json!(true);
            assert_eq!(
                recorded(&message).executable("plumivox").unwrap(),
                Path::new("old-target/release/plumivox")
            );
        }

        #[test]
        fn a_library_target_is_ignored() {
            let mut message = base();
            message["target"]["kind"] = json!(["lib"]);
            assert!(recorded(&message).executable("plumivox").is_err());
        }

        #[test]
        fn an_artifact_without_an_executable_is_ignored() {
            let mut message = base();
            message["executable"] = Value::Null;
            assert!(recorded(&message).executable("plumivox").is_err());
        }

        #[test]
        fn an_unrequested_binary_is_ignored() {
            let mut message = base();
            message["target"]["name"] = json!("unrelated");
            assert!(recorded(&message).executable("unrelated").is_err());
        }

        #[test]
        fn the_same_executable_twice_is_accepted() {
            let arm = artifact("plumivox", "custom/aarch64-apple-darwin/release/plumivox");
            let mut artifacts = recorded(&arm);
            assert!(artifacts.record(&arm, PACKAGE, NAMES).is_ok());
        }

        #[test]
        fn a_different_executable_for_the_same_name_is_refused() {
            let arm = artifact("plumivox", "custom/aarch64-apple-darwin/release/plumivox");
            let other = artifact("plumivox", "other/aarch64-apple-darwin/release/plumivox");
            let mut artifacts = recorded(&arm);
            assert_eq!(
                artifacts
                    .record(&other, PACKAGE, NAMES)
                    .unwrap_err()
                    .to_string(),
                "Cargo returned multiple executables for plumivox"
            );
        }

        #[test]
        fn separate_builds_keep_separate_executables() {
            let arm = artifact("plumivox", "custom/aarch64-apple-darwin/release/plumivox");
            let other = artifact("plumivox", "other/aarch64-apple-darwin/release/plumivox");
            let (first, second) = (recorded(&arm), recorded(&other));
            assert_ne!(
                first.executable("plumivox").unwrap(),
                second.executable("plumivox").unwrap()
            );
        }
    }
}
