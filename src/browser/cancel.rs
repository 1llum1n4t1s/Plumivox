//! 取消合図（tokio の `CancellationToken` → 同期の CDP 処理から確かめられる形）。
//!
//! CDP の送受信は同期処理（入出力スレッド＋チャネル待ち）で、待ちの各所が短い間隔で取消を見て抜ける。
//! `CancellationToken::is_cancelled` は原子的な確認で非同期ランタイムを要しないため、
//! 橋渡しは薄い包みで足りる。取消が無い呼び出し（終了処理の `Browser.close` など）は [`CancelSignal::never`] を使う。

use std::time::{Duration, Instant};

use tokio_util::sync::CancellationToken;

use super::BrowserError;

/// 同期処理から確かめる取消合図（複製しても同じ取消を指す）
#[derive(Debug, Clone, Default)]
pub struct CancelSignal(Option<CancellationToken>, Option<Instant>);

impl CancelSignal {
    /// tokio の取消トークンに結び付ける
    pub fn new(token: CancellationToken) -> CancelSignal {
        CancelSignal(Some(token), None)
    }

    /// 取消されない合図
    pub fn never() -> CancelSignal {
        CancelSignal(None, None)
    }

    /// 同じ取消に加えて、`at` を過ぎても取消された扱いにする合図（期限で待ちを打ち切る）
    pub fn until(&self, at: Instant) -> CancelSignal {
        CancelSignal(self.0.clone(), Some(at))
    }

    /// 取消が要求されたか
    pub fn is_cancelled(&self) -> bool {
        self.0.as_ref().is_some_and(CancellationToken::is_cancelled)
            || self.1.is_some_and(|at| Instant::now() >= at)
    }

    /// 取消が要求されていたら `Err(Cancelled)`
    pub fn check(&self) -> Result<(), BrowserError> {
        if self.is_cancelled() {
            Err(BrowserError::Cancelled)
        } else {
            Ok(())
        }
    }

    /// 取消を見ながら待つ
    pub fn sleep(&self, duration: Duration) -> Result<(), BrowserError> {
        let deadline = Instant::now() + duration;
        loop {
            self.check()?;
            let now = Instant::now();
            if now >= deadline {
                return Ok(());
            }
            std::thread::sleep((deadline - now).min(Duration::from_millis(50)));
        }
    }
}
