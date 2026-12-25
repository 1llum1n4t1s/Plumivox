//! Google Chrome の実行ファイルの場所を特定する。
//!
//! 対象は Google Chrome だけ（Edge・Chromium は探さない）。
//! - Windows: App Paths レジストリ（HKLM → HKCU）→ Program Files → Program Files (x86) → LOCALAPPDATA
//! - macOS: `/Applications/Google Chrome.app/...` → `~/Applications/Google Chrome.app/...`
//!
//! 本番ビルドは場所の上書き手段を持たない。`test-fixture` ビルドは偽 Chrome の場所を示す
//! [`TEST_CHROME_ENV`] だけを見て、本物の Chrome は探さない（無ければ `BROWSER_UNAVAILABLE`）。

use std::path::PathBuf;

use super::BrowserError;

/// 試験用ビルド（`test-fixture`）だけが読む、偽 Chrome の実行ファイルの場所
pub const TEST_CHROME_ENV: &str = "PLUMIVOX_BROWSER_TEST_CHROME";

/// Chrome の実行ファイルを探す。見つからなければ `Unavailable`
pub fn find_chrome() -> Result<PathBuf, BrowserError> {
    locate().ok_or_else(|| BrowserError::Unavailable("Google Chrome was not found".to_string()))
}

#[cfg(feature = "test-fixture")]
fn locate() -> Option<PathBuf> {
    std::env::var_os(TEST_CHROME_ENV)
        .filter(|v| !v.is_empty())
        .map(PathBuf::from)
        .filter(|p| p.is_file())
}

#[cfg(not(feature = "test-fixture"))]
fn locate() -> Option<PathBuf> {
    candidates().into_iter().find(|p| p.is_file())
}

#[cfg(not(feature = "test-fixture"))]
fn candidates() -> Vec<PathBuf> {
    let mut list = Vec::new();
    #[cfg(windows)]
    {
        for hive in [
            windows_sys::Win32::System::Registry::HKEY_LOCAL_MACHINE,
            windows_sys::Win32::System::Registry::HKEY_CURRENT_USER,
        ] {
            if let Some(path) = win::read_default_value(
                hive,
                r"SOFTWARE\Microsoft\Windows\CurrentVersion\App Paths\chrome.exe",
            ) {
                list.push(PathBuf::from(path));
            }
        }
        let tail = r"Google\Chrome\Application\chrome.exe";
        for name in ["ProgramFiles", "ProgramFiles(x86)", "LOCALAPPDATA"] {
            if let Some(root) = std::env::var_os(name) {
                list.push(PathBuf::from(root).join(tail));
            }
        }
        list = absolute_only(list);
    }
    #[cfg(target_os = "macos")]
    {
        let tail = "Google Chrome.app/Contents/MacOS/Google Chrome";
        list.push(PathBuf::from("/Applications").join(tail));
        if let Some(home) = std::env::var_os("HOME") {
            list.push(PathBuf::from(home).join("Applications").join(tail));
        }
        list = absolute_only(list);
    }
    list
}

/// 絶対パスの候補だけにする（空や相対の環境変数から作った候補は、作業フォルダーのファイルを指すので使わない）
#[cfg(any(
    test,
    all(not(feature = "test-fixture"), any(windows, target_os = "macos"))
))]
fn absolute_only(list: Vec<PathBuf>) -> Vec<PathBuf> {
    list.into_iter().filter(|p| p.is_absolute()).collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn candidates_made_from_empty_or_relative_variables_are_dropped() {
        let absolute = std::env::temp_dir().join("chrome.exe");
        let list = vec![
            PathBuf::from("").join("chrome.exe"),
            PathBuf::from("relative").join("chrome.exe"),
            absolute.clone(),
        ];
        assert_eq!(absolute_only(list), vec![absolute]);
    }
}

#[cfg(all(windows, not(feature = "test-fixture")))]
mod win {
    use windows_sys::Win32::Foundation::{ERROR_MORE_DATA, ERROR_SUCCESS};
    use windows_sys::Win32::System::Registry::{HKEY, RRF_RT_REG_SZ, RegGetValueW};

    /// キーの既定値（REG_SZ）を読む
    pub fn read_default_value(hive: HKEY, sub_key: &str) -> Option<String> {
        let key: Vec<u16> = sub_key.encode_utf16().chain(std::iter::once(0)).collect();
        let mut len: u32 = 1024;
        loop {
            let mut buf = vec![0u16; (len as usize).div_ceil(2)];
            let mut size = (buf.len() * 2) as u32;
            // SAFETY: key は NUL 終端、buf は size バイトの書き込み可能な領域
            let rc = unsafe {
                RegGetValueW(
                    hive,
                    key.as_ptr(),
                    std::ptr::null(),
                    RRF_RT_REG_SZ,
                    std::ptr::null_mut(),
                    buf.as_mut_ptr().cast(),
                    &mut size,
                )
            };
            match rc {
                ERROR_SUCCESS => {
                    let chars = (size as usize / 2).min(buf.len());
                    let end = buf[..chars].iter().position(|&c| c == 0).unwrap_or(chars);
                    return String::from_utf16(&buf[..end]).ok();
                }
                ERROR_MORE_DATA if size > len => len = size,
                _ => return None,
            }
        }
    }
}
