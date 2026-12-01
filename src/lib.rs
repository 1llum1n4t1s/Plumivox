mod agent_dirs;
mod api_rejection;
// Setup（Velopack）導入版の起動時処理・自動更新・Claude Code/Codex への登録。
pub mod app_update;
// ブラウザ（CDP）で X を操作する層。`--login`（login_cli）と x/（投稿・読み取り・汎用操作）が使う。
pub mod browser;
pub mod config;
mod connect;
pub mod error;
// 人が読む文言（CLI・セットアップ・Setup 版の案内）の9言語辞書と言語判定。MCP の経路からは使わない。
pub mod locale;
// `--login`: 専用プロファイルの Chrome を画面ありで開き、X へのログインを利用者に手で行ってもらう。
pub mod login_cli;
// X のユーザー名ごとの投稿の一時停止（冷却）。全プロセス共通の状態ファイルで管理する。
mod post_guard;
pub mod post_guard_cli;
// 拒否文面のローカル記録（既定は無効。`--rejection-log` で期限付きに有効化）。
pub mod rejection_log;
pub mod server;
pub mod setup;
// 状態ルートの解決と、本人限定の保存先の作法（冷却ガード・拒否記録・ブラウザのプロファイル・更新状態が使う）。
mod storage;
// Toolport ゲートウェイが既に Plumivox を提供しているかの判定（Remnifold・Edictora と同一内容）。
mod toolport;
#[cfg(windows)]
mod windows_identity;
// X（x.com）の操作手順（ブラウザ層の上）。
pub mod x;
pub use server::{Options, run_stdio};
#[cfg(test)]
mod test_dir;
#[cfg(feature = "test-fixture")]
pub mod test_support;
