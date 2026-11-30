use super::*;
use std::os::unix::fs::{MetadataExt, OpenOptionsExt, PermissionsExt, symlink};
use std::{
    io::{Read, Write},
    os::{
        fd::{AsRawFd, FromRawFd},
        unix::process::CommandExt,
    },
    time::Instant,
};

/// 標準の PTY でセットアップを動かし、質問の文言が出るたびに答えを返す。
/// `extra_args` は `--setup --settings-path <target>` の後ろに付ける引数、`env` は隔離の状態フォルダーと偽 Chrome。
fn terminal_wizard(
    binary: &Path,
    target: &Path,
    extra_args: &[String],
    env: &[(String, String)],
    answers: &[(String, String)],
) -> Result<(String, usize, std::process::ExitStatus)> {
    let (mut master, mut slave) = (-1, -1);
    // openptyの両端を直ちにFileへ所有させ、失敗・期限超過でも必ず閉じる。
    ensure!(
        unsafe {
            libc::openpty(
                &mut master,
                &mut slave,
                std::ptr::null_mut(),
                std::ptr::null_mut(),
                std::ptr::null_mut(),
            )
        } == 0,
        "Cannot allocate setup PTY"
    );
    let mut master = unsafe { fs::File::from_raw_fd(master) };
    let slave = unsafe { fs::File::from_raw_fd(slave) };
    let mut command = std::process::Command::new(binary);
    command
        .args(["--setup", "--settings-path"])
        .arg(target)
        .args(extra_args);
    for name in [
        "PLUMIVOX_SECRETS_FILE",
        "PLUMIVOX_DEFAULT_ACCOUNT",
        "PLUMIVOX_STATE_DIR",
        "PLUMIVOX_TEST_HOOKS",
    ] {
        command.env_remove(name);
    }
    // 質問文を日本語の期待値で照合するため、表示言語を固定する（OS・CI の言語に依存させない）。
    command.env("PLUMIVOX_LANGUAGE", "ja");
    command.envs(env.iter().cloned());
    command
        .stdin(Stdio::from(slave.try_clone()?))
        .stdout(Stdio::from(slave.try_clone()?))
        .stderr(Stdio::from(slave));
    // pre_exec内はasync-signal-safeなOS呼出しだけに限定する。
    unsafe {
        command.pre_exec(|| {
            if libc::setsid() == -1 {
                return Err(std::io::Error::last_os_error());
            }
            if libc::ioctl(0, libc::TIOCSCTTY as libc::c_ulong, 0) == -1 {
                return Err(std::io::Error::last_os_error());
            }
            Ok(())
        });
    }
    struct Child(std::process::Child);
    impl Drop for Child {
        fn drop(&mut self) {
            let _ = self.0.kill();
            let _ = self.0.wait();
        }
    }
    let mut child = Child(command.spawn()?);
    drop(command);
    let deadline = Instant::now() + Duration::from_secs(25);
    let mut output = Vec::new();
    let mut pending = Vec::new();
    let mut index = 0;
    let mut buffer = [0u8; 65536];
    loop {
        ensure!(
            Instant::now() < deadline,
            "Setup terminal deadline exceeded"
        );
        let mut poll = libc::pollfd {
            fd: master.as_raw_fd(),
            events: libc::POLLIN,
            revents: 0,
        };
        let ready = unsafe { libc::poll(&mut poll, 1, 100) };
        if ready < 0 {
            let error = std::io::Error::last_os_error();
            if error.kind() == std::io::ErrorKind::Interrupted {
                continue;
            }
            return Err(error.into());
        }
        if ready == 0 {
            if child.0.try_wait()?.is_some() {
                break;
            }
            continue;
        }
        let length = match master.read(&mut buffer) {
            Ok(0) => break,
            Ok(n) => n,
            Err(error) if error.raw_os_error() == Some(libc::EIO) => break,
            Err(error) if error.kind() == std::io::ErrorKind::Interrupted => continue,
            Err(error) => return Err(error.into()),
        };
        output.extend_from_slice(&buffer[..length]);
        pending.extend_from_slice(&buffer[..length]);
        ensure!(
            output.len() <= 4 * 1024 * 1024,
            "Setup terminal output limit exceeded"
        );
        while index < answers.len() {
            let (prompt, answer) = &answers[index];
            let Some(at) = pending
                .windows(prompt.len())
                .position(|window| window == prompt.as_bytes())
            else {
                break;
            };
            pending.drain(..at + prompt.len());
            master.write_all(answer.as_bytes())?;
            master.write_all(b"\n")?;
            index += 1;
        }
    }
    let status = loop {
        if let Some(status) = child.0.try_wait()? {
            break status;
        }
        ensure!(Instant::now() < deadline, "Setup process did not exit");
        std::thread::sleep(Duration::from_millis(10));
    };
    Ok((String::from_utf8_lossy(&output).into_owned(), index, status))
}
fn owned_metadata(path: &Path) -> Result<fs::Metadata> {
    let metadata = fs::symlink_metadata(path)?;
    ensure!(
        !metadata.file_type().is_symlink() && (metadata.is_file() || metadata.is_dir()),
        "Private path must be a regular file or directory without links"
    );
    ensure!(
        metadata.uid() == unsafe { libc::geteuid() },
        "Private path must belong to the current user"
    );
    Ok(metadata)
}
fn private(path: &Path) -> Result<()> {
    ensure!(
        owned_metadata(path)?.permissions().mode() & 0o077 == 0,
        "Private path is publicly accessible"
    );
    Ok(())
}
fn set_owned_file_mode(path: &Path, mode: u32) -> Result<()> {
    let before = owned_metadata(path)?;
    ensure!(
        before.is_file(),
        "Permission fixture must be a regular file"
    );
    let file = fs::OpenOptions::new()
        .read(true)
        .custom_flags(libc::O_NOFOLLOW | libc::O_CLOEXEC)
        .open(path)?;
    let opened = file.metadata()?;
    ensure!(
        opened.is_file()
            && opened.uid() == unsafe { libc::geteuid() }
            && opened.dev() == before.dev()
            && opened.ino() == before.ino(),
        "Permission fixture changed before opening"
    );
    // 検査した本人所有のファイル記述子だけを変更し、置換されたパスを辿らない。
    file.set_permissions(fs::Permissions::from_mode(mode))?;
    let after = owned_metadata(path)?;
    ensure!(
        after.dev() == opened.dev()
            && after.ino() == opened.ino()
            && after.permissions().mode() & 0o777 == mode,
        "Permission fixture changed during update"
    );
    Ok(())
}
async fn cli(
    args: &[String],
    env: &[(String, String)],
    expected: i32,
    secrets: &[String],
) -> Result<String> {
    let mut all = vec!["--setup".into()];
    all.extend_from_slice(args);
    let out = execute(&binary(), &all, env).await?;
    let output = text(&out);
    no_leak(&output, secrets)?;
    ensure!(
        out.status.code() == Some(expected),
        "Native setup unexpected status: {output}"
    );
    Ok(output)
}
pub async fn run() -> Result<()> {
    let mut suite = Suite::new("PLUMIVOX_NATIVE_SETUP_E2E_OUTPUT_DIR", "native-setup-macos")?;
    private(suite.output())?;
    // 旧 API キー（旧 `twitterapi_io` の節にだけ入れる値）。新しい設定・出力へ写されないことを確かめる。
    let secrets = ["setup-synthetic-api-never-display"]
        .map(String::from)
        .to_vec();
    for secret in &secrets {
        suite.add_secret(secret.clone());
    }
    let settings = suite.output().join("settings.json");
    // 偽 Chrome と隔離の状態フォルダー（渡さないと本物のプロファイルの場所に作ってしまう）。
    let fake_chrome = env!("CARGO_BIN_EXE_plumivox-fake-chrome");
    let state = suite.output().join("state");
    let env_of = |state: &Path| -> Vec<(String, String)> {
        vec![
            ("PLUMIVOX_STATE_DIR".into(), state.display().to_string()),
            ("PLUMIVOX_BROWSER_TEST_CHROME".into(), fake_chrome.into()),
        ]
    };
    let legacy_profile = |user: &str| json!({"user_name":user,"api_key":secrets[0]});
    let initial = json!({"unrelated":{"preserve":["keep",7]},"twitterapi_io":{"primary":legacy_profile("Primary"),"secondary":legacy_profile("Secondary"),"default_account":"primary"}});
    macro_rules! case {($name:expr,$body:block)=>{{let result:Result<()>=async $body.await;suite.record($name,result);}};}
    case!(
        "native-wizard-writes-x-accounts-creates-profile-and-asks-no-secrets",
        {
            let target = suite.output().join("wizard-settings.json");
            let answers = vec![("Xユーザー名 (@なし): ".to_string(), "Wizard".to_string())];
            let (program, terminal_target, environment) =
                (binary(), target.clone(), env_of(&state));
            let (transcript, answered, status) = tokio::task::spawn_blocking(move || {
                terminal_wizard(
                    &program,
                    &terminal_target,
                    &["--account".into(), "wizard".into(), "--no-login".into()],
                    &environment,
                    &answers,
                )
            })
            .await??;
            no_leak(&transcript, &secrets)?;
            ensure!(answered == 1 && status.success(), "Wizard terminal failed");
            for removed in [
                "APIキー",
                "Xパスワード",
                "Xログインメール",
                "2FA",
                "VPSホスト",
                "SSHユーザー",
            ] {
                ensure!(
                    !transcript.contains(removed),
                    "A removed credential or VPS prompt was shown: {removed}"
                );
            }
            let doc = document(&target)?;
            ensure!(
                doc == json!({"x_accounts":{"wizard":{"user_name":"Wizard"},"default_account":"wizard"}}),
                "Unexpected settings: {doc}"
            );
            private(&target)?;
            ensure!(
                fs::read_dir(state.join("browser"))?.count() == 1,
                "The profile folder was not created"
            );
            let before = fs::read(&target)?;
            cli(
                &[
                    "--check".into(),
                    "--settings-path".into(),
                    target.display().to_string(),
                    "--account".into(),
                    "wizard".into(),
                ],
                &env_of(&state),
                0,
                &secrets,
            )
            .await?;
            ensure!(fs::read(&target)? == before);
            Ok(())
        }
    );
    fs::write(&settings, initial.to_string())?;
    set_owned_file_mode(&settings, 0o600)?;
    case!(
        "native-default-only-keeps-legacy-section-and-carries-names",
        {
            cli(
                &[
                    "--settings-path".into(),
                    settings.display().to_string(),
                    "--set-default-account".into(),
                    "secondary".into(),
                ],
                &[],
                0,
                &secrets,
            )
            .await?;
            let doc = document(&settings)?;
            // 旧節は書き換えず、`x_accounts` へ設定名・ユーザー名・既定のアカウントだけを引き継ぐ。
            ensure!(
                doc["twitterapi_io"] == initial["twitterapi_io"]
                    && doc["unrelated"] == initial["unrelated"]
                    && doc["x_accounts"]
                        == json!({"primary":{"user_name":"Primary"},"secondary":{"user_name":"Secondary"},"default_account":"secondary"}),
                "Unexpected settings: {doc}"
            );
            private(&settings)?;
            let before = fs::read(&settings)?;
            ensure!(
                cli(
                    &[
                        "--settings-path".into(),
                        settings.display().to_string(),
                        "--set-default-account".into(),
                        "missing".into()
                    ],
                    &[],
                    1,
                    &secrets
                )
                .await?
                .contains("DEFAULT_ACCOUNT_INVALID")
            );
            ensure!(fs::read(&settings)? == before);
            Ok(())
        }
    );
    case!("native-wizard-refuses-same-account-name", {
        let before = fs::read(&settings)?;
        for account in ["primary", "PRIMARY"] {
            ensure!(
                cli(
                    &[
                        "--settings-path".into(),
                        settings.display().to_string(),
                        "--account".into(),
                        account.into(),
                        "--no-login".into()
                    ],
                    &env_of(&state),
                    1,
                    &secrets
                )
                .await?
                .contains("SETTINGS_EXISTS")
            );
            ensure!(fs::read(&settings)? == before);
        }
        Ok(())
    });
    case!(
        "native-wizard-refuses-same-user-name-under-another-account",
        {
            let before = fs::read(&settings)?;
            let answers = vec![("Xユーザー名 (@なし): ".to_string(), "@primary".to_string())];
            let (program, target, environment) = (binary(), settings.clone(), env_of(&state));
            let (transcript, _, status) = tokio::task::spawn_blocking(move || {
                terminal_wizard(
                    &program,
                    &target,
                    &["--account".into(), "another".into(), "--no-login".into()],
                    &environment,
                    &answers,
                )
            })
            .await??;
            ensure!(
                !status.success() && transcript.contains("USER_DUPLICATE"),
                "The duplicate user name was not refused: {transcript}"
            );
            ensure!(fs::read(&settings)? == before);
            Ok(())
        }
    );
    case!(
        "native-check-reports-duplicates-bad-default-profile-and-chrome",
        {
            let wizard = suite.output().join("wizard-settings.json");
            let check = |target: &Path| -> Vec<String> {
                vec![
                    "--check".into(),
                    "--settings-path".into(),
                    target.display().to_string(),
                    "--account".into(),
                    "wizard".into(),
                ]
            };
            let duplicate = suite.output().join("duplicate-users.json");
            let mut doc = document(&wizard)?;
            doc["x_accounts"]["twin"] = json!({"user_name":"@wizard"});
            fs::write(&duplicate, doc.to_string())?;
            set_owned_file_mode(&duplicate, 0o600)?;
            let output = cli(&check(&duplicate), &env_of(&state), 1, &secrets).await?;
            ensure!(output.contains("USER_DUPLICATE_IN_SETTINGS"), "{output}");
            let bad_default = suite.output().join("bad-default.json");
            let mut doc = document(&wizard)?;
            doc["x_accounts"]["default_account"] = json!("missing");
            fs::write(&bad_default, doc.to_string())?;
            set_owned_file_mode(&bad_default, 0o600)?;
            let output = cli(&check(&bad_default), &env_of(&state), 1, &secrets).await?;
            ensure!(output.contains("DEFAULT_ACCOUNT_INVALID"), "{output}");
            let empty = suite.output().join("empty-state");
            let output = cli(&check(&wizard), &env_of(&empty), 1, &secrets).await?;
            ensure!(output.contains("BROWSER_PROFILE_MISSING"), "{output}");
            let mut no_chrome = env_of(&state);
            no_chrome.retain(|(name, _)| name != "PLUMIVOX_BROWSER_TEST_CHROME");
            no_chrome.push((
                "PLUMIVOX_BROWSER_TEST_CHROME".into(),
                suite.output().join("absent-chrome").display().to_string(),
            ));
            let output = cli(&check(&wizard), &no_chrome, 1, &secrets).await?;
            ensure!(output.contains("BROWSER_UNAVAILABLE"), "{output}");
            Ok(())
        }
    );
    case!("native-check-rejects-links", {
        let linked = suite.output().join("linked-settings.json");
        symlink(&settings, &linked)?;
        ensure!(
            cli(
                &[
                    "--check".into(),
                    "--settings-path".into(),
                    linked.display().to_string(),
                    "--account".into(),
                    "primary".into()
                ],
                &env_of(&state),
                1,
                &secrets
            )
            .await?
            .contains("PATH_INVALID")
        );
        Ok(())
    });
    suite.finish()
}
