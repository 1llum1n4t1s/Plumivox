//! CI固有の処理。checkout前の最小bootstrapだけはworkflow内のRustで行う。
use crate::{Result, build, root};
use serde_json::Value;
use std::{
    env, fs,
    io::Write,
    process::Command,
    thread,
    time::{Duration, Instant},
};

/// 同じ実行の別jobを待つ上限。jobの`timeout-minutes`より先に、理由を示して失敗させる。
const JOB_WAIT_LIMIT: Duration = Duration::from_secs(40 * 60);
const JOB_POLL_INTERVAL: Duration = Duration::from_secs(10);
/// 一時的なAPIの失敗を、続けて何回まで許すか。
const JOB_POLL_FAILURES: u32 = 5;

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

/// 名前を挙げたjobがすべて成功したか。まだ無い・終わっていないjobがあればfalse、成功以外で終わったjobがあれば失敗。
fn jobs_succeeded(response: &Value, names: &[&str]) -> Result<bool> {
    let jobs = response["jobs"]
        .as_array()
        .ok_or("job一覧の形式が不正です")?;
    let mut done = true;
    for name in names {
        let mut found = jobs.iter().filter(|job| job["name"] == *name);
        let job = found.next();
        if found.next().is_some() {
            return Err(format!("同じ名前のjobが複数あります: {name}").into());
        }
        match job {
            Some(job) if job["status"] == "completed" => {
                if job["conclusion"] != "success" {
                    return Err(format!("{name}が成功していません: {}", job["conclusion"]).into());
                }
            }
            _ => done = false,
        }
    }
    Ok(done)
}

/// 同じ実行で並行して動く検証jobの成功を待つ。ビルドを検証と並行させつつ、署名・保存・配信は検証の成功後にだけ進める。
/// `WAIT_JOBS`はjob名を`;`で区切ったもの。`WAIT_SETTLE_SECONDS`は、成功を確かめた後にさらに置く間隔。
fn wait_jobs() -> Result {
    let jobs = required("WAIT_JOBS")?;
    let names: Vec<&str> = jobs.split(';').map(str::trim).collect();
    if names.iter().any(|name| name.is_empty()) {
        return Err("WAIT_JOBSが不正です".into());
    }
    let settle = match env::var("WAIT_SETTLE_SECONDS") {
        Ok(value) => Duration::from_secs(value.parse()?),
        Err(_) => Duration::ZERO,
    };
    let path = format!(
        "repos/{}/actions/runs/{}/jobs?filter=latest&per_page=100",
        required("GITHUB_REPOSITORY")?,
        required("GITHUB_RUN_ID")?
    );
    let deadline = Instant::now() + JOB_WAIT_LIMIT;
    let mut failures = 0;
    loop {
        match output("gh", &["api", &path]) {
            Ok(body) => {
                failures = 0;
                if jobs_succeeded(&serde_json::from_slice(&body)?, &names)? {
                    break;
                }
            }
            Err(error) => {
                failures += 1;
                if failures >= JOB_POLL_FAILURES {
                    return Err(error);
                }
            }
        }
        if Instant::now() >= deadline {
            return Err(format!("検証jobの完了を待つ上限を超えました: {jobs}").into());
        }
        thread::sleep(JOB_POLL_INTERVAL);
    }
    println!("検証jobの成功を確認しました: {jobs}");
    thread::sleep(settle);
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
        "ci-wait-jobs" => wait_jobs(),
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

    mod jobs_succeeded {
        use super::*;
        use serde_json::json;

        const NAMES: &[&str] = &["verify (check)", "verify (test-e2e)"];

        fn job(name: &str, status: &str, conclusion: Value) -> Value {
            json!({"name": name, "status": status, "conclusion": conclusion})
        }

        fn passed(name: &str) -> Value {
            job(name, "completed", json!("success"))
        }

        fn state(jobs: Vec<Value>) -> std::result::Result<bool, String> {
            jobs_succeeded(&json!({"jobs": jobs}), NAMES).map_err(|error| error.to_string())
        }

        #[test]
        fn every_named_job_succeeded() {
            let jobs = vec![passed(NAMES[0]), passed(NAMES[1])];
            assert_eq!(state(jobs), Ok(true));
        }

        #[test]
        fn a_failure_of_an_unnamed_job_is_ignored() {
            let other = job("unix", "completed", json!("failure"));
            let jobs = vec![other, passed(NAMES[0]), passed(NAMES[1])];
            assert_eq!(state(jobs), Ok(true));
        }

        #[test]
        fn a_job_that_is_not_listed_yet_is_waited_for() {
            assert_eq!(state(vec![passed(NAMES[0])]), Ok(false));
        }

        #[test]
        fn a_running_job_is_waited_for() {
            let running = job(NAMES[1], "in_progress", Value::Null);
            assert_eq!(state(vec![passed(NAMES[0]), running]), Ok(false));
        }

        #[test]
        fn a_failed_job_is_refused_while_another_is_running() {
            let running = job(NAMES[0], "in_progress", Value::Null);
            let failed = job(NAMES[1], "completed", json!("failure"));
            assert_eq!(
                state(vec![running, failed]),
                Err("verify (test-e2e)が成功していません: \"failure\"".into())
            );
        }

        #[test]
        fn a_skipped_job_is_refused() {
            let skipped = job(NAMES[1], "completed", json!("skipped"));
            assert_eq!(
                state(vec![passed(NAMES[0]), skipped]),
                Err("verify (test-e2e)が成功していません: \"skipped\"".into())
            );
        }

        #[test]
        fn a_name_shared_by_two_jobs_is_refused() {
            let jobs = vec![passed(NAMES[0]), passed(NAMES[0]), passed(NAMES[1])];
            assert_eq!(
                state(jobs),
                Err("同じ名前のjobが複数あります: verify (check)".into())
            );
        }

        #[test]
        fn a_response_without_jobs_is_refused() {
            let error = jobs_succeeded(&json!({"message": "Not Found"}), NAMES).unwrap_err();
            assert_eq!(error.to_string(), "job一覧の形式が不正です");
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
