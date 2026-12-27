//! Setup（Velopack）導入版の Plumivox を、Claude Code・Codex の MCP として登録・解除する。
//!
//! - 登録は公式 CLI だけで行う（`claude mcp add --scope user plumivox -- <exe> --stdio`、
//!   `codex mcp add plumivox -- <exe> --stdio`）。設定ファイルを直接書き換えない。
//! - Claude Code のフックは使わない（Plumivox は MCP だけを提供する）。
//! - 登録前に `mcp get plumivox` で今の登録を確かめる。既にこの実行ファイルを指していれば触らない
//!   （外して付け直す間に打ち切られると登録が消えたままになり、使用中のセッションにも影響するため）。
//!   別の場所（旧プラグインの `dist` や別の導入先）を指す同名の登録だけを remove → add で置き換える。
//!   登録が無ければ add だけを行う。利用者が無効にした登録（codex の `enabled = false`）は、登録では触らない。
//! - codex は無効な登録に理由の行だけを返すので、`mcp get plumivox --json` で確かめる。claude は作業フォルダーの
//!   local・project の登録を利用者単位より先に返すので、CLI は状態フォルダーを作業フォルダーにして呼ぶ。
//! - 解除は、この実行ファイルを指す登録だけを外す（別の場所を指す登録は保つ）。
//! - CLI は PATH 上の実行ファイルだけを探す（Windows は `.exe` だけ。スクリプトのラッパーは使わない）。
//! - どの呼び出しも時間制限付き（[`crate::app_update::process::run`]）。Velopack のフックからは1回3秒、
//!   フック以外（`--update-apply`・`--uninstall-setup --apply`・引数なしの起動・stdio の背景スレッド）では30秒。
//!   失敗は例外にせず、結果を文字列で返す（フックの失敗でインストールや更新を止めないため）。
use crate::app_update::process::{self, RunError};
use serde_json::Value;
use std::{
    ffi::OsStr,
    path::{Path, PathBuf},
    process::Command,
    sync::atomic::{AtomicU64, Ordering},
    time::Duration,
};

/// 登録する MCP サーバーの名前。
pub const SERVER_NAME: &str = "plumivox";
/// Setup 版が登録する CLI の名前（`claude` と `codex`）。
pub const SETUP_TOOLS: [&str; 2] = ["claude", "codex"];
/// Velopack のフックから呼ぶ CLI 1回あたりの上限（既定）。更新後のフックは15秒で打ち切られるため、
/// get・remove・add の3回でも収まりやすいよう1回を3秒に制限する。
pub const HOOK_CLI_TIMEOUT: Duration = Duration::from_secs(3);
/// フック以外で登録をやり直すときの上限。Velopack の打ち切りが無いので長めにし、フックで3秒に
/// 収まらなかった登録をここで完了させる。
pub const RETRY_CLI_TIMEOUT: Duration = Duration::from_secs(30);
/// CLI の標準出力・標準エラーを読む上限。
const OUTPUT_LIMIT: u64 = 64 * 1024;

/// このプロセスで CLI 呼び出しに使う上限（ミリ秒）。プロセスごとに役割が1つ（フック・ログオン時の適用・
/// MCP など）なので、フック以外の入口で一度だけ [`set_cli_timeout`] で引き上げる。
static CLI_TIMEOUT_MS: AtomicU64 = AtomicU64::new(HOOK_CLI_TIMEOUT.as_millis() as u64);

/// CLI 呼び出しの上限を変える（フック以外の入口から、登録をやり直す前に呼ぶ）。
pub fn set_cli_timeout(timeout: Duration) {
    CLI_TIMEOUT_MS.store(timeout.as_millis() as u64, Ordering::SeqCst);
}

fn cli_timeout() -> Duration {
    Duration::from_millis(CLI_TIMEOUT_MS.load(Ordering::SeqCst))
}

/// 終了した CLI の結果。`Ok` は終了コード 0 の標準出力、`Err` は非 0 のときの出力。
type Exited = Result<String, String>;

/// CLI を1回実行する。起動できない・時間切れは Err。
fn run_cli<S: AsRef<OsStr>>(cli: &Path, args: &[S]) -> Result<Exited, RunError> {
    let mut command = Command::new(cli);
    command.args(args);
    if let Some(dir) = working_dir() {
        command.current_dir(dir);
    }
    // macOS の Setup 版は、インストーラーの `open` やログイン時の launchd から最小限の PATH で起動される
    // ことがある。npm で入れた CLI は `#!/usr/bin/env node` のスクリプトで、node は CLI と同じフォルダーに
    // あることが多いため、CLI のフォルダーを PATH の先頭に足す。
    #[cfg(target_os = "macos")]
    if let Some(dir) = cli.parent() {
        let mut paths = vec![dir.to_path_buf()];
        if let Some(existing) = std::env::var_os("PATH") {
            paths.extend(std::env::split_paths(&existing));
        }
        if let Ok(joined) = std::env::join_paths(paths) {
            command.env("PATH", joined);
        }
    }
    match process::run(command, cli_timeout(), OUTPUT_LIMIT) {
        Ok(stdout) => Ok(Ok(String::from_utf8_lossy(&stdout).into_owned())),
        Err(RunError::Failed(output)) => Ok(Err(String::from_utf8_lossy(&output).into_owned())),
        Err(error) => Err(error),
    }
}

/// CLI の作業フォルダー。導入先を作業フォルダーにするとアンインストールを妨げるので、状態フォルダーを使う。
fn working_dir() -> Option<PathBuf> {
    crate::app_update::state_dir()
        .or_else(dirs::home_dir)
        .filter(|dir| dir.is_absolute() && dir.is_dir())
}

/// パスを比較用に正規化する（区切りを / に揃え、小文字にする。Windows のパスは大小を区別しない）。
fn normalize_for_match(text: &str) -> String {
    text.replace('\\', "/").to_ascii_lowercase()
}

/// パス全体を比べる形にする（[`normalize_for_match`] に加えて、拡張パスの接頭辞を外す）。
fn comparable(path: &str) -> String {
    let text = normalize_for_match(path);
    match text.strip_prefix("//?/") {
        Some(rest) => match rest.strip_prefix("unc/") {
            Some(share) => format!("//{share}"),
            None => rest.to_string(),
        },
        None => text,
    }
}

/// `mcp get plumivox` で確かめた、今の登録の状態。
#[derive(Debug, PartialEq, Eq)]
enum Current {
    /// 登録が無い（CLI が非 0 で終わり、そう述べた）。
    Absent,
    /// この実行ファイルを指している。
    Mine,
    /// 別の場所を指している（旧プラグイン・別の導入先）。
    Foreign,
    /// CLI が非 0 で終わり、登録の有無が分からない（設定の破損など）。
    Unknown,
    /// 登録はあるが、出力から指し先を読めない。付け直すと利用者の設定を失い得るので、何も変えない。
    Unreadable,
    /// claude が local・project の登録を返し、利用者単位の登録の有無と指し先が分からない。
    Hidden,
    /// この実行ファイルを指し、無効にされている（codex）。
    DisabledMine,
    /// 別の場所を指し、無効にされている（codex）。
    DisabledForeign,
}

/// この実行ファイルを指す綴りの候補（比較用に正規化済み）。渡されたパス、実体を解決したパス、
/// `saved`（登録時のパス。呼び出し元が同じ実体と確かめたものだけを渡す）。
fn spellings(executable: &Path, saved: Option<&Path>) -> Vec<String> {
    let resolved = std::fs::canonicalize(executable).ok();
    [Some(executable), resolved.as_deref(), saved]
        .into_iter()
        .flatten()
        .map(|path| comparable(&path.to_string_lossy()))
        .collect()
}

/// 「`plumivox` は登録されていない」と述べる出力か。claude は `No MCP server named "plumivox"`、
/// codex は `No MCP server named 'plumivox' found.`、古い claude は `No MCP server found with name: plumivox`。
fn says_absent(output: &str) -> bool {
    let output = output.to_ascii_lowercase();
    [
        format!("no mcp server named \"{SERVER_NAME}\""),
        format!("no mcp server named '{SERVER_NAME}'"),
        format!("no mcp server found with name: {SERVER_NAME}"),
    ]
    .iter()
    .any(|message| output.contains(message))
}

/// 出力の `Scope:` の行が利用者単位以外を示すか（claude。行の無い形式は false）。
fn shows_another_scope(text: &str) -> bool {
    text.lines()
        .filter_map(|line| line.trim().strip_prefix("Scope:"))
        .any(|scope| !scope.trim_start().starts_with("User config"))
}

/// `mcp get` の結果から状態を決める（出力の形式に依存しないよう、実行ファイルのパスがあるかだけを見る）。
fn classify(exited: Result<&str, &str>, spellings: &[String]) -> Current {
    match exited {
        Err(output) if says_absent(output) => Current::Absent,
        Err(_) => Current::Unknown,
        Ok(text) if shows_another_scope(text) => Current::Hidden,
        // `--json` の無い codex が、無効な登録を理由の行だけで返す形。
        Ok(text)
            if text
                .trim_start()
                .starts_with(&format!("{SERVER_NAME} (disabled")) =>
        {
            Current::Unreadable
        }
        Ok(text) => {
            let text = normalize_for_match(text);
            if spellings.iter().any(|path| mentions(&text, path)) {
                Current::Mine
            } else {
                Current::Foreign
            }
        }
    }
}

/// `path` が、前後を行頭・行末・空白・引用符で区切られて現れるか（前側は拡張パスの接頭辞を挟んでもよい）。
/// 部分一致だけだと、`/Applications/…` の自分が `/Users/x/Applications/…` の別の導入にも一致する。
fn mentions(text: &str, path: &str) -> bool {
    let edge = |c: Option<char>| c.is_none_or(|c| c.is_whitespace() || c == '"' || c == '\'');
    text.match_indices(path).any(|(start, found)| {
        let before = &text[..start];
        let before = before.strip_suffix("//?/").unwrap_or(before);
        edge(before.chars().next_back()) && edge(text[start + found.len()..].chars().next())
    })
}

/// `codex mcp get plumivox --json` の結果から状態を決める。指し先は `transport.command` の完全一致で比べる。
fn classify_json(exited: Result<&str, &str>, spellings: &[String]) -> Current {
    let Ok(text) = exited else {
        return classify(exited, spellings);
    };
    let Ok(value) = serde_json::from_str::<Value>(text.trim()) else {
        return Current::Unreadable;
    };
    let transport = &value["transport"];
    let mine = match (transport["type"].as_str(), transport["command"].as_str()) {
        (Some("stdio"), Some(command)) => spellings.contains(&comparable(command)),
        (Some("stdio") | None, _) => return Current::Unreadable,
        _ => false,
    };
    match (value["enabled"].as_bool() == Some(false), mine) {
        (false, true) => Current::Mine,
        (false, false) => Current::Foreign,
        (true, true) => Current::DisabledMine,
        (true, false) => Current::DisabledForeign,
    }
}

fn current(cli: &Path, spellings: &[String], claude: bool) -> Result<Current, RunError> {
    if !claude {
        let exited = run_cli(cli, &["mcp", "get", SERVER_NAME, "--json"])?;
        // `--json` を知らない古い codex は引数の誤りで終わる。そのときだけ従来の形式で確かめ直す。
        if !matches!(&exited, Err(output) if output.contains("'--json'")) {
            return Ok(classify_json(
                exited.as_deref().map_err(String::as_str),
                spellings,
            ));
        }
    }
    let exited = run_cli(cli, &["mcp", "get", SERVER_NAME])?;
    Ok(classify(
        exited.as_deref().map_err(String::as_str),
        spellings,
    ))
}

/// 登録の引数。`claude` は利用者単位（`--scope user`）で、全プロジェクトから使えるようにする。
fn mcp_add_args(executable: &Path, claude: bool) -> Vec<String> {
    let mut args = vec!["mcp".to_string(), "add".to_string()];
    if claude {
        args.extend(["--scope".to_string(), "user".to_string()]);
    }
    args.extend([
        SERVER_NAME.to_string(),
        "--".to_string(),
        executable.to_string_lossy().into_owned(),
        "--stdio".to_string(),
    ]);
    args
}

fn mcp_remove_args(claude: bool) -> Vec<&'static str> {
    let mut args = vec!["mcp", "remove", SERVER_NAME];
    if claude {
        args.extend(["--scope", "user"]);
    }
    args
}

/// 1つの CLI へ登録する。結果は診断ログ用の短い状態名（`unchanged` / `registered` / `replaced`）と、
/// 無効な登録があって変えなかったか。
fn register_one(
    cli: &Path,
    executable: &Path,
    saved: Option<&Path>,
    claude: bool,
) -> Result<(&'static str, bool), String> {
    let describe = |error: RunError| format!("{error:?}");
    match current(cli, &spellings(executable, saved), claude).map_err(describe)? {
        Current::Mine => Ok(("unchanged", false)),
        Current::DisabledMine => Ok(("unchanged (disabled)", true)),
        Current::DisabledForeign => {
            Ok(("kept (disabled entry points at another executable)", true))
        }
        Current::Unreadable => Err("mcp get output not understood".to_string()),
        // 有無が分からないときも add は試みる（既にあれば CLI が拒否する）。
        Current::Absent | Current::Unknown | Current::Hidden => {
            run_cli(cli, &mcp_add_args(executable, claude))
                .map_err(describe)?
                .map_err(|_| "mcp add failed".to_string())?;
            Ok(("registered", false))
        }
        Current::Foreign => {
            // 別の場所を指す同名の登録を外してから付け直す。remove の失敗は add の失敗で検出する。
            let _ = run_cli(cli, &mcp_remove_args(claude));
            run_cli(cli, &mcp_add_args(executable, claude))
                .map_err(describe)?
                .map_err(|_| "mcp add failed after removing the previous entry".to_string())?;
            Ok(("replaced", false))
        }
    }
}

/// [`register_tools_for_setup`] の1つの CLI の結果。
pub struct SetupOutcome {
    /// CLI の名前（`claude` / `codex`）。
    pub tool: &'static str,
    /// 登録まで済んだか。CLI が見つからない・失敗した場合は false（次の機会に再試行してよい）。
    pub done: bool,
    /// 無効な登録があったため変えずに完了にした（`done` も true）。
    pub disabled: bool,
    /// 診断ログ用の1行。
    pub line: String,
}

/// 指定の CLI だけを登録する（未完了の CLI だけをやり直すために使う）。未知の名前は無視する。
/// どの失敗も例外にしない。`saved` は [`spellings`] と同じ、登録時のパス。
pub fn register_tools_for_setup(
    executable: &Path,
    saved: Option<&Path>,
    tools: &[&str],
) -> Vec<SetupOutcome> {
    let mut outcomes = Vec::new();
    for (tool, claude) in [("claude", true), ("codex", false)] {
        if !tools.contains(&tool) {
            continue;
        }
        let Some(cli) = find_cli(tool) else {
            outcomes.push(SetupOutcome {
                tool,
                done: false,
                disabled: false,
                line: format!("{tool}: CLI not found; skipped"),
            });
            continue;
        };
        outcomes.push(match register_one(&cli, executable, saved, claude) {
            Ok((status, disabled)) => SetupOutcome {
                tool,
                done: true,
                disabled,
                line: format!("{tool}: {status}"),
            },
            Err(error) => SetupOutcome {
                tool,
                done: false,
                disabled: false,
                line: format!("{tool}: failed: {error}"),
            },
        });
    }
    outcomes
}

/// 1つの CLI から、この実行ファイルを指す登録だけを外す。
fn unregister_one(cli: &Path, spellings: &[String], claude: bool) -> Result<&'static str, String> {
    let describe = |error: RunError| format!("{error:?}");
    match current(cli, spellings, claude).map_err(describe)? {
        Current::Unknown => Err("mcp get failed".to_string()),
        Current::Unreadable => Err("mcp get output not understood".to_string()),
        Current::Absent => Ok("absent"),
        Current::Hidden => Ok("kept (a local or project entry hides the user-level one)"),
        Current::Foreign | Current::DisabledForeign => Ok("kept (points at another executable)"),
        Current::Mine | Current::DisabledMine => {
            if run_cli(cli, &mcp_remove_args(claude))
                .map_err(describe)?
                .is_ok()
            {
                return Ok("removed");
            }
            // 非 0 でも、確かめ直して登録が無ければ「既に無い」として扱う。
            match current(cli, spellings, claude).map_err(describe)? {
                Current::Absent => Ok("absent"),
                _ => Err("mcp remove failed".to_string()),
            }
        }
    }
}

/// アンインストール（フック・`--uninstall-setup --apply`）から呼ぶ解除。導入先の実行ファイルを指す登録だけを
/// 消し、別の場所（旧プラグインなど）を指す登録は保つ。失敗は例外にせず結果の行で返し、2つ目の値で
/// 失敗があったかを返す（CLI が無い・登録が無い・別の登録を残した場合は失敗ではない）。
pub fn unregister_for_setup(executable: &Path, saved: Option<&Path>) -> (Vec<String>, bool) {
    let spellings = spellings(executable, saved);
    let mut lines = Vec::new();
    let mut failed = false;
    for (tool, claude) in [("claude", true), ("codex", false)] {
        let Some(cli) = find_cli(tool) else {
            lines.push(format!("{tool}: CLI not found on PATH; skipped"));
            continue;
        };
        lines.push(match unregister_one(&cli, &spellings, claude) {
            Ok(status) => format!("{tool}: {status}"),
            Err(error) => {
                failed = true;
                format!("{tool}: failed: {error}")
            }
        });
    }
    (lines, failed)
}

/// その CLI が見つかるか（プロセスを起動しない軽い確認。登録をやり直すべきかの判定に使う）。
pub fn cli_available(tool: &str) -> bool {
    find_cli(tool).is_some()
}

/// PATH から実行ファイルを探す（Windows は `.exe` だけを対象にし、スクリプトのラッパーは使わない）。
///
/// macOS では PATH に無ければ、CLI の代表的な導入先も探す。Setup 版の初回起動やログイン時の起動は
/// launchd の最小限の PATH で動くため。PATH を先に探すので、PATH に置いた CLI（検証用のスタブを含む）が
/// 常に優先される。
fn find_cli(name: &str) -> Option<PathBuf> {
    let file = if cfg!(windows) {
        format!("{name}.exe")
    } else {
        name.to_string()
    };
    let dirs: Vec<PathBuf> = std::env::var_os("PATH")
        .map(|path| std::env::split_paths(&path).collect())
        .unwrap_or_default();
    #[cfg(target_os = "macos")]
    let dirs: Vec<PathBuf> = dirs
        .into_iter()
        .chain(macos_cli_fallback_dirs(
            &std::env::var_os("HOME")
                .map(PathBuf::from)
                .unwrap_or_default(),
        ))
        .collect();
    dirs.into_iter()
        .filter(|dir| dir.is_absolute())
        .map(|dir| dir.join(&file))
        .find(|path| path.is_file())
}

/// macOS で PATH の後に探す、CLI の代表的な導入先（探す順）。
#[cfg(target_os = "macos")]
fn macos_cli_fallback_dirs(home: &Path) -> Vec<PathBuf> {
    let mut dirs = Vec::new();
    if home.is_absolute() {
        // Claude Code の公式インストーラー、旧来のローカル導入、npm の利用者単位の導入先。
        dirs.push(home.join(".local/bin"));
        dirs.push(home.join(".claude/local"));
        dirs.push(home.join(".npm-global/bin"));
    }
    // Homebrew（Apple Silicon と旧来の場所）。
    dirs.push(PathBuf::from("/opt/homebrew/bin"));
    dirs.push(PathBuf::from("/usr/local/bin"));
    dirs
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn get_output_is_classified_by_the_executable_path_only() {
        let exe = Path::new(r"C:\Users\a\AppData\Local\PlumivoxApp\current\plumivox.exe");
        let mine = spellings(exe, None);
        // 大小・区切りの違いは同じ実行ファイルとみなす。
        assert_eq!(
            classify(
                Ok(
                    "plumivox:\n  Command: c:/users/A/appdata/local/plumivoxapp/current/plumivox.exe\n  Args: --stdio\n"
                ),
                &mine
            ),
            Current::Mine
        );
        // 旧プラグインの dist を指す登録は別物。
        assert_eq!(
            classify(
                Ok(r"Command: C:\Users\a\.claude\plugins\plumivox\dist\plumivox.exe"),
                &mine
            ),
            Current::Foreign
        );
    }

    #[test]
    fn codex_json_is_compared_by_the_whole_command_and_keeps_the_disabled_flag() {
        let exe = Path::new(r"C:\A\current\plumivox.exe");
        let mine = spellings(exe, None);
        let entry = |enabled: bool, transport: &str| {
            let text = format!(
                r#"{{"name":"plumivox","enabled":{enabled},"disabled_reason":null,"transport":{transport}}}"#
            );
            classify_json(Ok(&text), &mine)
        };
        let own = r#"{"type":"stdio","command":"c:/a/current/plumivox.exe","args":["--stdio"]}"#;
        let other = r#"{"type":"stdio","command":"C:\\A\\current\\plumivox.exe.bak","args":[]}"#;
        assert_eq!(entry(true, own), Current::Mine);
        assert_eq!(entry(false, own), Current::DisabledMine);
        assert_eq!(entry(true, other), Current::Foreign);
        assert_eq!(entry(false, other), Current::DisabledForeign);
        assert_eq!(
            entry(
                true,
                r#"{"type":"streamable_http","url":"https://example.invalid"}"#
            ),
            Current::Foreign
        );
        assert_eq!(entry(true, r#"{"type":"stdio"}"#), Current::Unreadable);
        assert_eq!(classify_json(Ok("not json"), &mine), Current::Unreadable);
    }

    #[test]
    fn only_a_not_found_message_means_the_entry_is_absent() {
        for output in [
            r#"No MCP server named "plumivox". Configured servers: other"#,
            "Error: No MCP server named 'plumivox' found.",
            "NO MCP SERVER FOUND WITH NAME: plumivox",
        ] {
            assert_eq!(classify(Err(output), &[]), Current::Absent, "{output}");
        }
        for output in [
            "",
            "Error: failed to load configuration",
            r#"No MCP server named "other""#,
        ] {
            assert_eq!(classify(Err(output), &[]), Current::Unknown, "{output}");
        }
    }

    #[test]
    fn outputs_without_a_user_level_command_are_never_foreign() {
        let exe = Path::new(r"C:\A\current\plumivox.exe");
        let mine = spellings(exe, None);
        // codex は無効な登録に理由の行だけを返す。claude は local の登録があるとそちらを返す。
        for text in [
            "plumivox (disabled)\n",
            "plumivox:\n  Scope: Local config (private to you in this project)\n  Command: C:\\A\\current\\plumivox.exe\n",
        ] {
            let state = classify(Ok(text), &mine);
            assert!(
                !matches!(state, Current::Mine | Current::Foreign),
                "{text}: {state:?}"
            );
        }
    }

    #[cfg(windows)]
    #[test]
    fn another_spelling_of_the_same_file_is_mine() {
        let dir = crate::test_dir::TestDir::new("connect-junction");
        let real = dir.join("real");
        std::fs::create_dir(&real).unwrap();
        std::fs::write(real.join("plumivox.exe"), b"x").unwrap();
        let link = dir.join("link");
        crate::app_update::windows_junction::directory_junction(&link, &real).unwrap();
        let command = |path: &Path| format!("Command: {}", path.display());
        let through_link = link.join("plumivox.exe");
        let direct = std::fs::canonicalize(real.join("plumivox.exe")).unwrap();
        // 実体を解決した綴りと、登録時の綴り。
        let resolved = classify(Ok(&command(&direct)), &spellings(&through_link, None));
        let recorded = classify(
            Ok(&command(&through_link)),
            &spellings(&direct, Some(&through_link)),
        );
        std::fs::remove_dir(&link).unwrap();
        assert_eq!(resolved, Current::Mine);
        assert_eq!(recorded, Current::Mine);
    }

    #[test]
    fn a_path_that_only_contains_the_executable_is_foreign() {
        let exe = Path::new("/Applications/Plumivox.app/Contents/MacOS/plumivox");
        let classify_line = |line: &str| classify(Ok(line), &spellings(exe, None));
        for mine in [
            "  Command: /Applications/Plumivox.app/Contents/MacOS/plumivox\n  Args: --stdio",
            "command: \"/Applications/Plumivox.app/Contents/MacOS/plumivox\"",
            "/Applications/Plumivox.app/Contents/MacOS/plumivox --stdio",
            "Command: '/Applications/Plumivox.app/Contents/MacOS/plumivox'\r\n",
        ] {
            assert_eq!(classify_line(mine), Current::Mine, "{mine}");
        }
        for foreign in [
            "Command: /Users/x/Applications/Plumivox.app/Contents/MacOS/plumivox",
            "Command: /Applications/Plumivox.app/Contents/MacOS/plumivox-old",
            "Command: /Applications/Plumivox.app/Contents/MacOS/plumivox.bak",
        ] {
            assert_eq!(classify_line(foreign), Current::Foreign, "{foreign}");
        }
        // 空白を含むパスと、拡張パスの接頭辞。
        let exe = Path::new(r"C:\Users\a b\current\plumivox.exe");
        for mine in [
            r"Command: C:\Users\a b\current\plumivox.exe",
            r"Command: \\?\C:\Users\a b\current\plumivox.exe",
        ] {
            assert_eq!(
                classify(Ok(mine), &spellings(exe, None)),
                Current::Mine,
                "{mine}"
            );
        }
    }
}
