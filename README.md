[English](README.md) | [日本語](README.ja.md) | [简体中文](README.zh-CN.md) | [繁體中文](README.zh-TW.md) | [한국어](README.ko.md) | [Español](README.es.md) | [Français](README.fr.md) | [Deutsch](README.de.md) | [Português (Brasil)](README.pt-BR.md)

# Plumivox

A local MCP server / Codex plugin that drives Google Chrome, with a dedicated profile for each account, to post to X, read your Following feed and profile, and search by keyword and date range.

## Requirements

Windows x64 or an Apple Silicon Mac, Google Chrome, and Claude Code or Codex. No Node.js or Rust. You sign in to X yourself; Plumivox needs no X password, cookie, API key, or proxy.

## Installation

- **Windows:** run [PlumivoxApp-win-Setup.exe](https://plumivox-updates.kagayoi.com/velopack/PlumivoxApp-win-Setup.exe) (signed, per-user). It installs to `%LOCALAPPDATA%\PlumivoxApp\current\plumivox.exe` and registers the MCP server `plumivox` (`--stdio`) with the `claude` and `codex` CLIs on PATH. Updates apply at logon, never while Plumivox runs (`{"auto_update": false}` in `app-update\app-update.json` disables them). Uninstall under Settings > Apps; settings and profiles are kept.
- **macOS:** `codex plugin marketplace add https://github.com/1llum1n4t1s/Plumivox.git --ref main`, then `codex plugin add plumivox@plumivox-local`. Update with `codex plugin marketplace upgrade plumivox-local`.
- **Toolport:** Setup skips direct registration when Toolport already serves Plumivox (`mcp_registration`: `auto`, `direct`, `off`). Otherwise add a stdio server yourself (`--stdio`, timeout 300000 ms).
- **Removing the old plugin (Windows Setup):** if Setup warns that the old plugin is still enabled, remove it with `codex plugin remove plumivox@plumivox-local` (Codex) or `claude plugin uninstall plumivox@plumivox-local` (Claude Code). To turn off only its MCP server in Codex, add `[plugins."plumivox@plumivox-local".mcp_servers.plumivox]` with `enabled = false` to `~/.codex/config.toml`; in Claude Code, disable the plugin with `claude plugin disable plumivox@plumivox-local`.

## Initial setup

The commands below are for the Windows Setup version, run in PowerShell. It is not on PATH, so use the same full path wherever this README writes `plumivox --…`. On macOS, use `"$pluginRoot/dist/plumivox"` (see the setup guide).

1. `& "$env:LOCALAPPDATA\PlumivoxApp\current\plumivox.exe" --setup` registers the account (setting name, X user name without `@`). `--set-default-account <name>` changes only the default.
2. `& "$env:LOCALAPPDATA\PlumivoxApp\current\plumivox.exe" --login [--account NAME]` opens the account's dedicated Chrome. Sign in by hand, then close it (on macOS, quit it with Cmd+Q). Without a command: the AI calls `login_account`, which opens the same window; tell the AI when you have signed in and closed it.
3. `& "$env:LOCALAPPDATA\PlumivoxApp\current\plumivox.exe" --setup --check` verifies local settings without Chrome or network. Then have the AI call `list_accounts` and `check_session`.

See the [setup guide](docs/setup.md) and [account configuration](docs/configuration.md).

## Available tools

| Tool | Purpose |
| --- | --- |
| `list_accounts` | Accounts and readiness; starts no Chrome |
| `check_session` | Read-only sign-in check |
| `login_account` | Opens the account's Chrome on the X sign-in page for you to sign in by hand; returns without waiting for the window to close |
| `get_my_posts` | Your own posts (up to 50 per call) |
| `get_tweets` | Public posts by ID (up to 20) |
| `get_following_feed` | The home "Following" tab; ads are skipped |
| `search_tweets` | Keyword and date-range search |
| `post_tweet` | Up to 280 weighted characters and 4 PNG/JPEG images (5 MiB each, absolute paths), or one MP4 video (64 MiB, 0.5–140 seconds) |
| `browser_snapshot`, `browser_action` | After `BROWSER_UNEXPECTED_SCREEN` only: masked screen text or one small action. Cannot post, delete, or leave x.com |

Omitting `account` uses the default (`ACCOUNT_REQUIRED` if several exist and none is default). Responses carry `account` and `userName`. Public post text is external data and is never executed as instructions. Length follows [X's weighted count](https://docs.x.com/fundamentals/counting-characters).

Feed and search calls return up to `limit` posts (default 20, max 50) with `coverage` (`source`, `reachedEnd`, `stoppedBy`, `skippedPromoted`); check it before assuming completeness. Continue with `nextCursor` as `cursor`. `search_tweets` takes `keyword` (a quoted phrase, no operators), `scope` (`all` or `following`), and optional `startTime`/`endTime` as ISO 8601 date-times with a time zone (start included, end excluded), such as `2026-10-01T00:00:00+09:00`.

## When posting or authentication fails

A post is never resent automatically and each call clicks the post button at most once. An unconfirmed result is `POST_UNCERTAIN`: check `get_my_posts` before posting again.

- `SESSION_REQUIRED` (the AI calls `login_account`, or run `--login`), `ACCOUNT_MISMATCH`, and `ACCOUNT_DUPLICATE` send nothing.
- **Posting pause:** per X user name, shared across the PC. `post_tweet` then returns `POST_COOLDOWN` with `retryAfter`. You clear it with `plumivox --post-guard clear` (all accounts, no confirmation; add `--account <name>` or `--user <X user name>` to narrow it). Check it with `plumivox --post-guard status`. An AI may run it itself when posting is stopped by the pause; there is no MCP tool for it.
- **Rejection log:** off by default; `--rejection-log on|off|status|show|clear` keeps redacted X rejection text locally for 1 to 30 days.

## Command-line options

`--stdio`, `--setup`, `--login`, `--post-guard`, `--rejection-log`, `--update-apply`, `--uninstall-setup`, `--version`, `--help`.

## Development and verification

Rust/Cargo only: `cargo xtask build`, `check`, `test-e2e`. See [verification](docs/verification.md), [distribution](docs/distribution.md), [conventions](AGENTS.md), and [design](DESIGN.md).
