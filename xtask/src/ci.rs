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

    #[test]
    fn velopack_requires_the_tag_matching_the_cargo_version() {
        assert!(velopack_tag_check("tag", "v1.0.14", "1.0.14").is_ok());
        for (ref_type, ref_name) in [
            ("branch", "v1.0.14"),
            ("branch", "release/1.0.14"),
            ("branch", "main"),
            ("tag", "release/1.0.14"),
            ("tag", "1.0.14"),
            ("tag", "v1.0.13"),
            ("tag", "v1.0.15"),
            ("tag", "v1"),
            ("tag", "v1.0.14-rc"),
            ("tag", "V1.0.14"),
            ("", "v1.0.14"),
        ] {
            assert!(
                velopack_tag_check(ref_type, ref_name, "1.0.14").is_err(),
                "{ref_type} {ref_name}"
            );
        }
    }

    #[test]
    fn macos_requires_arm64_only() {
        assert!(architecture_set(b"arm64\n"));
        for value in [
            b"x86_64".as_slice(),
            b"arm64 x86_64",
            b"arm64 arm64",
            b"arm64 x86_64 i386",
            b"",
        ] {
            assert!(!architecture_set(value));
        }
    }

    #[test]
    fn summary_identity_cannot_inject_commands_or_markdown() {
        let valid = [
            "a".repeat(40),
            "12".into(),
            "1".into(),
            "windows-x64".into(),
        ];
        assert!(validate_identity(&valid).is_ok());
        let mut macos = valid.clone();
        macos[3] = "macos-arm64".into();
        assert!(validate_identity(&macos).is_ok());
        for (field, value) in [
            (0, "A".repeat(40)),
            (0, "a".repeat(39)),
            (1, "".into()),
            (1, "0".into()),
            (1, "01".into()),
            (2, "1\n```".into()),
            (3, "linux-x64".into()),
            (3, "macos-universal".into()),
            (3, "vps-linux-x86_64".into()),
        ] {
            let mut invalid = valid.clone();
            invalid[field] = value;
            assert!(validate_identity(&invalid).is_err());
        }
    }
}
