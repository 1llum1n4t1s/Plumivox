//! native E2E のうち、試験基盤の検査（証拠の出力先の検査）。MCP の一覧・アカウント一覧は `native_e2e.rs` が見る。
use super::*;

#[cfg(windows)]
fn windows_acl_evidence(path: &std::path::Path, add_shared: bool) -> Result<Value> {
    use std::{
        fs::OpenOptions,
        os::windows::{
            fs::{MetadataExt, OpenOptionsExt},
            io::AsRawHandle,
        },
        ptr::{null, null_mut},
    };
    use windows_sys::Win32::{
        Foundation::{CloseHandle, HANDLE, LocalFree},
        Security::{Authorization::*, *},
        Storage::FileSystem::{
            FILE_FLAG_BACKUP_SEMANTICS, FILE_FLAG_OPEN_REPARSE_POINT, FILE_READ_ATTRIBUTES,
            FILE_SHARE_READ, FILE_SHARE_WRITE, READ_CONTROL, WRITE_DAC,
        },
        System::Threading::{GetCurrentProcess, OpenProcessToken},
    };
    struct Local(*mut core::ffi::c_void);
    impl Drop for Local {
        fn drop(&mut self) {
            unsafe {
                LocalFree(self.0);
            }
        }
    }
    struct Handle(HANDLE);
    impl Drop for Handle {
        fn drop(&mut self) {
            unsafe {
                CloseHandle(self.0);
            }
        }
    }

    unsafe {
        let mut token = null_mut();
        ensure!(
            OpenProcessToken(GetCurrentProcess(), TOKEN_QUERY, &mut token) != 0,
            "Cannot inspect synthetic fixture user"
        );
        let token = Handle(token);
        let mut size = 0;
        GetTokenInformation(token.0, TokenUser, null_mut(), 0, &mut size);
        ensure!(
            size > 0 && size <= 65536,
            "Invalid synthetic fixture user information"
        );
        let mut user = vec![0usize; (size as usize).div_ceil(std::mem::size_of::<usize>())];
        ensure!(
            GetTokenInformation(
                token.0,
                TokenUser,
                user.as_mut_ptr().cast(),
                size,
                &mut size
            ) != 0,
            "Cannot inspect synthetic fixture user"
        );
        let sid = (*user.as_ptr().cast::<TOKEN_USER>()).User.Sid;
        // Suiteが保持する専用fixtureだけを開き、削除共有なしの同一handleで所有者確認・変更・再検査する。
        let file = OpenOptions::new()
            .access_mode(
                READ_CONTROL | FILE_READ_ATTRIBUTES | if add_shared { WRITE_DAC } else { 0 },
            )
            .share_mode(FILE_SHARE_READ | FILE_SHARE_WRITE)
            .custom_flags(FILE_FLAG_OPEN_REPARSE_POINT | FILE_FLAG_BACKUP_SEMANTICS)
            .open(path)?;
        let metadata = file.metadata()?;
        ensure!(
            metadata.is_dir() && metadata.file_attributes() & 0x400 == 0,
            "Synthetic ACL fixture must be a real directory"
        );
        let mut owner = null_mut();
        let mut dacl = null_mut();
        let mut original = null_mut();
        let information =
            OWNER_SECURITY_INFORMATION | GROUP_SECURITY_INFORMATION | DACL_SECURITY_INFORMATION;
        ensure!(
            GetSecurityInfo(
                file.as_raw_handle(),
                SE_FILE_OBJECT,
                information,
                &mut owner,
                null_mut(),
                &mut dacl,
                null_mut(),
                &mut original
            ) == 0,
            "Cannot inspect synthetic fixture security"
        );
        let _original = Local(original);
        ensure!(
            !owner.is_null() && EqualSid(owner, sid) != 0,
            "Synthetic directory owner differs from current user"
        );
        ensure!(!dacl.is_null(), "Synthetic fixture DACL is unrestricted");
        if add_shared {
            let everyone_text = "S-1-1-0".encode_utf16().chain(Some(0)).collect::<Vec<_>>();
            let mut everyone = null_mut();
            ensure!(
                ConvertStringSidToSidW(everyone_text.as_ptr(), &mut everyone) != 0,
                "Cannot prepare synthetic sharing principal"
            );
            let _everyone = Local(everyone);
            let entry = EXPLICIT_ACCESS_W {
                // FileSystemRights.Modify | DeleteSubdirectoriesAndFiles | Synchronize。
                grfAccessPermissions: 0x0013_01ff,
                grfAccessMode: GRANT_ACCESS,
                grfInheritance: OBJECT_INHERIT_ACE | CONTAINER_INHERIT_ACE,
                Trustee: TRUSTEE_W {
                    pMultipleTrustee: null_mut(),
                    MultipleTrusteeOperation: NO_MULTIPLE_TRUSTEE,
                    TrusteeForm: TRUSTEE_IS_SID,
                    TrusteeType: TRUSTEE_IS_WELL_KNOWN_GROUP,
                    ptstrName: everyone.cast(),
                },
            };
            let mut amended = null_mut();
            ensure!(
                SetEntriesInAclW(1, &entry, dacl, &mut amended) == 0,
                "Cannot prepare synthetic sharing ACE"
            );
            let _amended = Local(amended.cast());
            ensure!(
                SetSecurityInfo(
                    file.as_raw_handle(),
                    SE_FILE_OBJECT,
                    DACL_SECURITY_INFORMATION,
                    null_mut(),
                    null_mut(),
                    amended,
                    null()
                ) == 0,
                "Cannot install synthetic sharing ACE"
            );
        }
        let mut actual = null_mut();
        ensure!(
            GetSecurityInfo(
                file.as_raw_handle(),
                SE_FILE_OBJECT,
                information,
                &mut owner,
                null_mut(),
                &mut dacl,
                null_mut(),
                &mut actual
            ) == 0,
            "Cannot inspect resulting synthetic ACL"
        );
        let _actual = Local(actual);
        ensure!(
            !owner.is_null() && !dacl.is_null(),
            "Synthetic fixture security is unavailable"
        );
        let mut sddl = null_mut();
        ensure!(
            ConvertSecurityDescriptorToStringSecurityDescriptorW(
                actual,
                1,
                information,
                &mut sddl,
                null_mut()
            ) != 0,
            "Cannot record synthetic ACL evidence"
        );
        let _sddl = Local(sddl.cast());
        let mut len = 0;
        while *sddl.add(len) != 0 {
            len += 1;
        }
        let sddl = String::from_utf16(std::slice::from_raw_parts(sddl, len))?;
        let mut control = 0;
        let mut revision = 0;
        ensure!(
            GetSecurityDescriptorControl(actual, &mut control, &mut revision) != 0,
            "Cannot inspect synthetic ACL protection"
        );
        let mut shared = false;
        let mut delete_child = false;
        let mut only_owner = (*dacl).AceCount == 1;
        for index in 0..u32::from((*dacl).AceCount) {
            let mut ace = null_mut();
            ensure!(
                GetAce(dacl, index, &mut ace) != 0,
                "Cannot inspect synthetic ACL entry"
            );
            let allowed = &*ace.cast::<ACCESS_ALLOWED_ACE>();
            let principal = (&allowed.SidStart as *const u32).cast_mut().cast();
            only_owner &= allowed.Header.AceType == 0
                && EqualSid(principal, sid) != 0
                && allowed.Mask & 0x001f_01ff == 0x001f_01ff;
            if allowed.Header.AceType == 0 && IsWellKnownSid(principal, WinWorldSid) != 0 {
                shared |= allowed.Mask & 0x0003_01bf == 0x0003_01bf;
                delete_child |= allowed.Mask & 0x40 != 0;
            }
        }
        Ok(
            json!({"sddl":sddl, "shared":shared,"deleteChild":delete_child,
            "ownerMatches":EqualSid(owner,sid)!=0,"protected":control & SE_DACL_PROTECTED != 0,"onlyOwner":only_owner}),
        )
    }
}

/// 証拠の出力先の検査（Suite）。`output` は Suite が持つ作業フォルダー。
pub fn containment(output: &std::path::Path) -> Result<()> {
    {
        {
            for root in [
                std::path::PathBuf::from(env!("CARGO_MANIFEST_DIR")),
                dirs::home_dir().unwrap().join(".codex"),
                dirs::home_dir().unwrap().join(".claude"),
            ] {
                // 実際の証拠出力先の検査（support::contains）を通し、
                // 「.」始まりの子は内側、名前が前方一致するだけの兄弟は外側と判定することを確かめる。
                // ファイルシステムには触れない。
                ensure!(crate::support::contains(&root.join(".hidden"), &root));
                ensure!(!crate::support::contains(
                    &root.with_file_name(format!(
                        "{}-other",
                        root.file_name().unwrap().to_string_lossy()
                    )),
                    &root
                ));
                // Windowsは大文字小文字を区別しないため、表記違いでも内側と判定する。
                // 非ASCII文字の大小変換は往復で一致しないことがあるため、ASCIIだけを変える。
                #[cfg(windows)]
                ensure!(crate::support::contains(
                    &std::path::PathBuf::from(root.to_string_lossy().to_ascii_uppercase())
                        .join(".hidden"),
                    &root
                ));
            }
            let filesystem_root = output.ancestors().last().unwrap().to_path_buf();
            let root_error = crate::support::Suite::new_at(filesystem_root, "synthetic-root-guard")
                .err()
                .ok_or_else(|| {
                    anyhow::anyhow!("Filesystem root was accepted as evidence output")
                })?;
            ensure!(
                root_error.to_string().contains("filesystem root"),
                "Filesystem root was not rejected by the root guard: {root_error}"
            );
            #[cfg(unix)]
            {
                use std::os::unix::fs::{MetadataExt, PermissionsExt};
                let public = output.join("synthetic-suite-public-root");
                std::fs::create_dir(&public)?;
                std::fs::set_permissions(&public, std::fs::Permissions::from_mode(0o755))?;
                let before = std::fs::metadata(&public)?;
                ensure!(
                    before.uid() == unsafe { libc::geteuid() } && before.mode() & 0o777 == 0o755
                );
                ensure!(
                    crate::support::Suite::new_at(public.clone(), "synthetic-public-root").is_err(),
                    "Public evidence directory was accepted"
                );
                ensure!(
                    std::fs::metadata(&public)?.mode() == before.mode(),
                    "Rejected evidence directory permissions were changed"
                );
                ensure!(
                    std::fs::read_dir(&public)?.next().is_none(),
                    "Rejected evidence directory was written before validation"
                );
                let private = output.join("synthetic-suite-private-root");
                std::fs::create_dir(&private)?;
                std::fs::set_permissions(&private, std::fs::Permissions::from_mode(0o700))?;
                let metadata = std::fs::metadata(&private)?;
                ensure!(
                    metadata.uid() == unsafe { libc::geteuid() }
                        && metadata.mode() & 0o777 == 0o700
                );
                let accepted = crate::support::Suite::new_at(private, "synthetic-private-root")?;
                accepted.write_json("synthetic.json", &json!({"synthetic":true}))?;
            }
            #[cfg(windows)]
            {
                let shared = output.join("synthetic-suite-shared-root");
                let _initial = crate::support::Suite::new_at(
                    shared.clone(),
                    "synthetic-windows-private-root",
                )?;
                ensure!(std::fs::read_dir(&shared)?.next().is_none());
                drop(_initial);
                // 全祖先がprivateの専用空dirだけに合成の共有ACEを追加する。
                // 所有者を先に照合し、所有者の変更や既存ACLの修復は行わない。
                let before = windows_acl_evidence(&shared, true)?;
                ensure!(
                    before["ownerMatches"] == true
                        && before["shared"] == true
                        && before["deleteChild"] == true,
                    "Synthetic sharing ACE was not installed"
                );
                let rejected = crate::support::Suite::new_at(
                    shared.clone(),
                    "synthetic-windows-reject-shared",
                )
                .err()
                .ok_or_else(|| anyhow::anyhow!("Shared Windows evidence directory was accepted"))?;
                ensure!(
                    rejected.to_string().contains("DACL")
                        && rejected.to_string().contains("shared"),
                    "Shared directory was not rejected at its DACL boundary: {rejected}"
                );
                let after = windows_acl_evidence(&shared, false)?;
                ensure!(
                    after["sddl"] == before["sddl"],
                    "Rejected shared directory DACL was modified"
                );
                ensure!(
                    std::fs::read_dir(&shared)?.next().is_none(),
                    "Rejected shared directory was written"
                );
                let child = shared.join("synthetic-private-child");
                let accepted = crate::support::Suite::new_at(
                    child.clone(),
                    "synthetic-windows-new-private-child",
                )?;
                let child_acl = windows_acl_evidence(&child, false)?;
                ensure!(
                    child_acl["ownerMatches"] == true
                        && child_acl["protected"] == true
                        && child_acl["onlyOwner"] == true,
                    "New Windows evidence directory did not receive a protected owner-only DACL"
                );
                ensure!(
                    windows_acl_evidence(&shared, false)?["sddl"] == before["sddl"],
                    "Creating a private child modified its shared parent DACL"
                );
                accepted.write_json("synthetic.json", &json!({"synthetic":true}))?;
                let moved_child = shared.join("synthetic-private-child-renamed");
                let moved_parent = output.join("synthetic-suite-shared-root-renamed");
                for (source, destination) in [(&child, &moved_child), (&shared, &moved_parent)] {
                    let error = std::fs::rename(source, destination).err().ok_or_else(|| {
                        anyhow::anyhow!("Suite lease allowed evidence directory replacement")
                    })?;
                    // Windowsは開いたディレクトリの改名をACCESS_DENIEDでも拒否する。
                    // 後段で同じ経路の改名がdrop後に成功することまで確認する。
                    ensure!(
                        matches!(error.raw_os_error(), Some(5 | 32)),
                        "Suite lease produced an unexpected rename failure for {}: {error}",
                        source.display()
                    );
                    ensure!(
                        source.exists() && !destination.exists(),
                        "Failed lease rename changed evidence paths"
                    );
                }
                drop(accepted);
                std::fs::rename(&child, &moved_child)
                    .context("Dropping Suite did not release child directory lease")?;
                std::fs::rename(&shared, &moved_parent)
                    .context("Dropping Suite did not release parent rename")?;
                ensure!(
                    moved_parent
                        .join("synthetic-private-child-renamed/synthetic.json")
                        .is_file()
                );
            }
        }
    }
    Ok(())
}
