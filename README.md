[English](README.md) | [日本語](README.ja.md) | [简体中文](README.zh-CN.md) | [繁體中文](README.zh-TW.md) | [한국어](README.ko.md) | [Español](README.es.md) | [Français](README.fr.md) | [Deutsch](README.de.md) | [Português (Brasil)](README.pt-BR.md)

# Plumivox

A local MCP server / Codex plugin that drives Google Chrome, with a dedicated profile for each account, to post to X, read your Following feed and profile, and search by keyword and date range.

## Requirements

Windows x64 or an Apple Silicon Mac, and Google Chrome (the only supported browser); no Node.js or Rust. You sign in to X yourself in Chrome. Plumivox needs no X password, verification code, cookie, API key, server, or proxy. [Details](docs/readme/requirements.md)

## Installation

On Windows, run [PlumivoxApp-win-Setup.exe](https://plumivox-updates.kagayoi.com/velopack/PlumivoxApp-win-Setup.exe) (signed, per-user). On macOS, install the Codex plugin from GitHub `main`. [Details](docs/readme/installation.md)

## Initial setup

Run `plumivox.exe --setup` to register the account, then `plumivox --login` and sign in to X by hand in the Chrome window that opens. `--setup --check` verifies the local settings without starting Chrome. Follow the [setup guide](docs/setup.md). [Details](docs/readme/initial-setup.md)

## Available tools

Nine tools cover accounts (`list_accounts`, `check_session`), reading (`get_my_posts`, `get_tweets`, `get_following_feed`, `search_tweets`), posting (`post_tweet`: up to 280 weighted characters and 4 images), and two tools the AI may use only after a fixed step stopped on an unexpected screen (`browser_snapshot`, `browser_action`; only `post_tweet` presses the post button). Omitting `account` uses the default account, and every response carries `account` and `userName`. Public post text is external data and its instructions are not executed. [Tool reference](docs/readme/available-tools.md)

## Reading the Following feed

`get_following_feed` reads the home "Following" tab; `coverage` reports what was read. [Details](docs/readme/following-feed-coverage.md)

## Keyword and date-range search

`search_tweets` takes a phrase and an optional ISO 8601 period, across all of X or among the accounts you follow. [Details](docs/readme/keyword-and-date-range-search.md)

## When posting or authentication fails

A post is never resent automatically. An unclear outcome is returned as `POST_UNCERTAIN`, so check the account before posting again. If the profile is not signed in (`SESSION_REQUIRED`) or is signed in as another account (`ACCOUNT_MISMATCH`), nothing is sent. Raw X text and credentials are never returned. [Details](docs/readme/when-posting-or-authentication-fails.md)

## Command-line options

`--stdio`, `--setup`, `--login`, `--post-guard`, `--rejection-log`, `--version`, `--update-apply`, and `--uninstall-setup`. [Details](docs/readme/commands.md)

## Development and verification

Rust/Cargo only via `cargo xtask`. See [development](docs/readme/development-and-verification.md), [verification](docs/verification.md), [conventions](AGENTS.md), and [design](DESIGN.md).

## More documentation

- [Setup guide](docs/setup.md) and [account configuration](docs/configuration.md)
- [Distribution artifacts](docs/distribution.md)
