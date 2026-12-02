//! CI固有の処理。checkout前の最小bootstrapだけはworkflow内のRustで行う。
use crate::{Result, build, root};
use std::{env, fs, io::Write, process::Command};

fn required(name: &str) -> Result<String> {
    let value = env::var(name).map_err(|_| format!("{name}が必要です"))?;
    if value.is_empty() || value.contains(['\r', '\n']) {
        return Err(format!("{name}が不正です").into());
    }
    Ok(value)
}

fn output(program: &str, args: &[&str]) -> Result<Vec<u8>> {
    let result = crate::quiet(&mut Command::new(program))
        .args(args)
        .output()?;
    if !result.status.success() {
        // security等の生エラーに資格情報を含めない。
        return Err(format!("CIコマンドが失敗しました: {program}").into());
    }
    Ok(result.stdout)
}

fn architecture_set(bytes: &[u8]) -> bool {
    let mut arches = String::from_utf8_lossy(bytes)
        .split_whitespace()
        .map(str::to_owned)
        .collect::<Vec<_>>();
    arches.sort();
    arches == ["arm64"]
}

fn validate_identity(values: &[String]) -> Result {
    if values.len() != 4 {
        return Err("CI成果物identityの項目数が不正です".into());
    }
    // 旧macos-universalはR2から取得だけでき、新規の保存対象ではないため、
    // R2の資格情報を読む前にここで拒否する。
    if values[3] == "macos-universal" {
        return Err("CI成果物identityが不正です".into());
    }
    // 検証規則はr2::Identityを正本にする。小文字40桁のcommitと先頭0なしの正整数だけを
    // 通すため、Step Summaryへ改行・バッククォート等を注入できない。
    crate::r2::Identity {
        commit: values[0].clone(),
        run: values[1].clone(),
        attempt: values[2].clone(),
        target: values[3].clone(),
    }
    .validate()
}

fn identity() -> Result<Vec<String>> {
    let values = [
        "ARTIFACT_COMMIT",
        "ARTIFACT_RUN",
        "ARTIFACT_ATTEMPT",
        "ARTIFACT_TARGET",
    ]
    .map(required)
    .into_iter()
    .collect::<Result<Vec<_>>>()?;
    validate_identity(&values)?;
    Ok(values)
}

fn artifact_upload() -> Result {
    let id = identity()?;
    crate::r2::execute(&[
        "artifact-upload".into(),
        "--commit".into(),
        id[0].clone(),
        "--run".into(),
        id[1].clone(),
        "--attempt".into(),
        id[2].clone(),
        "--target".into(),
        id[3].clone(),
    ])?;
    let mut summary = fs::OpenOptions::new()
        .append(true)
        .open(required("GITHUB_STEP_SUMMARY")?)?;
    writeln!(
        summary,
        "### R2 artifact identity\n\n```text\ncargo xtask artifact-download --commit {} --run {} --attempt {} --target {} --output <new-directory>\n```",
        id[0], id[1], id[2], id[3]
    )?;
    Ok(())
}

/// workflowの単独cargo呼出しから呼ぶ。
pub fn execute(command: &str) -> Result {
    match command {
        "ci-install-targets" => {
            let target = required("ARTIFACT_TARGET")?;
            if !matches!(target.as_str(), "windows-x64" | "macos-arm64") {
                return Err("不正な配布対象です".into());
            }
            if target == "macos-arm64" {
                output("rustup", &["target", "add", "aarch64-apple-darwin"])?;
            }
            Ok(())
        }
        "ci-distribution-build" => {
            let target = required("ARTIFACT_TARGET")?;
            if !matches!(
                (env::consts::OS, target.as_str()),
                ("windows", "windows-x64") | ("macos", "macos-arm64")
            ) {
                return Err("不正な配布対象です".into());
            }
            // ビルド（依存crateのbuild scriptを含む）には署名用Secretsを渡さないため、ここでは署名しない。
            // Windowsはworkflowの次のstepでSigiluneが`dist/plumivox.exe`へ署名し、
            // `ci-windows-verify-signature`で確認してから保存する。
            build(false)?;
            if target == "macos-arm64"
                && !architecture_set(&output(
                    "/usr/bin/lipo",
                    &[
                        "-archs",
                        root()
                            .join("dist/plumivox")
                            .to_str()
                            .ok_or("不正な配布パス")?,
                    ],
                )?)
            {
                return Err("macOS成果物はARM64単独である必要があります".into());
            }
            Ok(())
        }
        // Windows配布物は、Secretsを持つ署名step（workflowからSigiluneを直接実行）で署名した後、
        // Secretsを渡さないこのコマンドで本人の署名・タイムスタンプを確認してからR2へ保存する。
        #[cfg(windows)]
        "ci-windows-verify-signature" => {
            if required("ARTIFACT_TARGET")? != "windows-x64" {
                return Err("署名検証の対象はwindows-x64です".into());
            }
            crate::windows_signing::verify(&root().join("dist/plumivox.exe"))
        }
        "ci-artifact-upload" => artifact_upload(),
        // distribution.yml の velopack job の最初の確認。タグ（GITHUB_REF_TYPE=tag）で、タグ名が `v<版>`（Cargo.toml の版）と
        // 一致するときだけ進める（配信する版を取り違えないため。版の読み取りは cargo を動かさない）。
        "ci-velopack-tag" => {
            let version =
                crate::velopack::package_version(&fs::read_to_string(root().join("Cargo.toml"))?)?;
            velopack_tag_check(
                &required("GITHUB_REF_TYPE")?,
                &required("GITHUB_REF_NAME")?,
                &version,
            )
        }
        _ => Err("未知または対象OS外のCIコマンドです".into()),
    }
}

/// Setup の配信は、タグ `v<版>` が Cargo.toml の版と一致するときだけ許す（ブランチ・別名のタグは拒否する）。
fn velopack_tag_check(ref_type: &str, ref_name: &str, version: &str) -> Result<()> {
    if ref_type != "tag" {
        return Err(format!(
            "Setupの配信はタグv{version}で実行してください（現在: {ref_type} {ref_name}）"
        )
        .into());
    }
    if ref_name != format!("v{version}") {
        return Err(format!(
            "Setupの配信はタグv{version}で実行してください（現在のタグ: {ref_name}）"
        )
        .into());
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    mod velopack_tag_check {
        use super::*;

        fn refused(ref_type: &str, ref_name: &str) -> String {
            velopack_tag_check(ref_type, ref_name, "1.0.14")
                .unwrap_err()
                .to_string()
        }

        #[test]
        fn the_tag_matching_the_cargo_version_is_accepted() {
            assert!(velopack_tag_check("tag", "v1.0.14", "1.0.14").is_ok());
        }

        #[test]
        fn a_branch_with_the_version_name_is_refused() {
            assert_eq!(
                refused("branch", "v1.0.14"),
                "Setupの配信はタグv1.0.14で実行してください（現在: branch v1.0.14）"
            );
        }

        #[test]
        fn an_empty_ref_type_is_refused() {
            assert_eq!(
                refused("", "v1.0.14"),
                "Setupの配信はタグv1.0.14で実行してください（現在:  v1.0.14）"
            );
        }

        #[test]
        fn a_tag_without_the_v_prefix_is_refused() {
            assert_eq!(
                refused("tag", "1.0.14"),
                "Setupの配信はタグv1.0.14で実行してください（現在のタグ: 1.0.14）"
            );
        }

        #[test]
        fn an_older_tag_is_refused() {
            assert_eq!(
                refused("tag", "v1.0.13"),
                "Setupの配信はタグv1.0.14で実行してください（現在のタグ: v1.0.13）"
            );
        }

        #[test]
        fn a_prerelease_tag_is_refused() {
            assert_eq!(
                refused("tag", "v1.0.14-rc"),
                "Setupの配信はタグv1.0.14で実行してください（現在のタグ: v1.0.14-rc）"
            );
        }

        #[test]
        fn an_uppercase_v_tag_is_refused() {
            assert_eq!(
                refused("tag", "V1.0.14"),
                "Setupの配信はタグv1.0.14で実行してください（現在のタグ: V1.0.14）"
            );
        }
    }

    mod architecture_set {
        use super::*;

        #[test]
        fn arm64_alone_is_accepted() {
            assert!(architecture_set(b"arm64\n"));
        }

        #[test]
        fn x86_64_alone_is_refused() {
            assert!(!architecture_set(b"x86_64"));
        }

        #[test]
        fn a_universal_binary_is_refused() {
            assert!(!architecture_set(b"arm64 x86_64"));
        }

        #[test]
        fn a_repeated_arm64_is_refused() {
            assert!(!architecture_set(b"arm64 arm64"));
        }

        #[test]
        fn no_architecture_is_refused() {
            assert!(!architecture_set(b""));
        }
    }

    mod validate_identity {
        use super::*;

        fn valid() -> Vec<String> {
            vec![
                "a".repeat(40),
                "12".into(),
                "1".into(),
                "windows-x64".into(),
            ]
        }

        fn with(field: usize, value: String) -> Vec<String> {
            let mut values = valid();
            values[field] = value;
            values
        }

        #[test]
        fn a_windows_identity_is_accepted() {
            assert!(validate_identity(&valid()).is_ok());
        }

        #[test]
        fn a_macos_arm64_identity_is_accepted() {
            assert!(validate_identity(&with(3, "macos-arm64".into())).is_ok());
        }

        #[test]
        fn the_legacy_universal_target_is_refused_before_the_store_is_read() {
            let error = validate_identity(&with(3, "macos-universal".into()))
                .unwrap_err()
                .to_string();
            assert_eq!(error, "CI成果物identityが不正です");
        }

        #[test]
        fn an_uppercase_commit_is_refused() {
            assert!(validate_identity(&with(0, "A".repeat(40))).is_err());
        }

        #[test]
        fn a_short_commit_is_refused() {
            assert!(validate_identity(&with(0, "a".repeat(39))).is_err());
        }

        #[test]
        fn an_empty_run_is_refused() {
            assert!(validate_identity(&with(1, String::new())).is_err());
        }

        #[test]
        fn a_zero_run_is_refused() {
            assert!(validate_identity(&with(1, "0".into())).is_err());
        }

        #[test]
        fn a_run_with_a_leading_zero_is_refused() {
            assert!(validate_identity(&with(1, "01".into())).is_err());
        }

        #[test]
        fn an_attempt_that_injects_markdown_is_refused() {
            assert!(validate_identity(&with(2, "1\n```".into())).is_err());
        }

        #[test]
        fn an_unsupported_target_is_refused() {
            assert!(validate_identity(&with(3, "linux-x64".into())).is_err());
        }

        #[test]
        fn a_vps_target_is_refused() {
            assert!(validate_identity(&with(3, "vps-linux-x86_64".into())).is_err());
        }
    }

    mod execute {
        use super::*;

        #[test]
        fn an_unknown_command_is_refused() {
            let error = execute("ci-unknown").unwrap_err().to_string();
            assert_eq!(error, "未知または対象OS外のCIコマンドです");
        }
    }
}
