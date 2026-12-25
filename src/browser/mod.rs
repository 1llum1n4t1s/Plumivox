//! ブラウザ（Chrome DevTools Protocol）で X を操作する層。
//!
//! 同期の CDP クライアントとページ操作を持つ。Node.js・npm・ブラウザ操作クレートは使わない。
//! 後続の段階で埋めるモジュール（chrome・launcher・host・network・script・select・snapshot）は今は空。

pub mod cancel;
pub mod cdp;
pub mod chrome;
mod embedded;
pub mod host;
pub mod human;
pub mod launcher;
pub mod network;
pub mod page;
pub mod script;
pub mod select;
pub mod snapshot;

use crate::error::AppError;

/// ブラウザ層の失敗。固定の短い説明だけを持ち、ブラウザ・ページ由来の生の文面は MCP 応答へ出さない
/// （`Cdp`・`JavaScript` の中身はローカルの診断用で、`AppError` への変換では落とす）。
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum BrowserError {
    /// CDP の失敗（接続断・エラー応答・接続先の拒否など）
    Cdp(String),
    /// 応答・イベント待ちの時間切れ
    Timeout(String),
    /// 取消
    Cancelled,
    /// ページ内スクリプトの例外
    JavaScript(String),
    /// ファイル・スレッドなど OS の失敗
    Io(String),
    /// Google Chrome が見つからない・起動できない
    Unavailable(String),
    /// デバッグポートなしで、同じプロファイルの Chrome が既に開いている
    ProfileInUse,
    /// 同じプロファイルを別のプロセスが使用中で、待ち上限を超えた
    Busy,
}

impl std::fmt::Display for BrowserError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            BrowserError::Cdp(m)
            | BrowserError::Timeout(m)
            | BrowserError::JavaScript(m)
            | BrowserError::Io(m)
            | BrowserError::Unavailable(m) => f.write_str(m),
            BrowserError::Cancelled => f.write_str("cancelled"),
            BrowserError::ProfileInUse => {
                f.write_str("the browser profile is open without DevTools")
            }
            BrowserError::Busy => f.write_str("the browser profile is in use by another operation"),
        }
    }
}

impl std::error::Error for BrowserError {}

impl From<std::io::Error> for BrowserError {
    fn from(e: std::io::Error) -> Self {
        BrowserError::Io(e.to_string())
    }
}

impl From<BrowserError> for AppError {
    fn from(e: BrowserError) -> Self {
        match e {
            BrowserError::Cdp(_) => {
                AppError::new("BROWSER_CDP_ERROR", "The browser connection failed.")
            }
            BrowserError::Timeout(_) => {
                AppError::new("BROWSER_TIMEOUT", "The browser did not respond in time.")
            }
            BrowserError::Cancelled => {
                AppError::new("BROWSER_CANCELLED", "The operation was cancelled.")
            }
            BrowserError::JavaScript(_) => {
                AppError::new("BROWSER_SCRIPT_ERROR", "The in-page script failed.")
            }
            BrowserError::Io(_) => AppError::new(
                "BROWSER_IO_ERROR",
                "A local browser file or thread operation failed.",
            ),
            BrowserError::Unavailable(_) => AppError::new(
                "BROWSER_UNAVAILABLE",
                "Google Chrome could not be found or started.",
            ),
            BrowserError::ProfileInUse => AppError::new(
                "BROWSER_PROFILE_IN_USE",
                "The Plumivox Chrome profile is already open in a Chrome window without remote debugging. Close that window and retry.",
            ),
            BrowserError::Busy => AppError::new(
                "BROWSER_BUSY",
                "Another Plumivox operation is using the browser profile. Retry shortly.",
            ),
        }
    }
}
