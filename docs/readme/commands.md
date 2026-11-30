# Command-line options

The options of `plumivox.exe` (`plumivox` on macOS). Without options, a terminal launch of the Setup installation shows the getting-started guide; otherwise the stdio MCP server runs.

| Option | Purpose |
| --- | --- |
| `--stdio` | Run the stdio MCP server (used by Claude Code and Codex) |
| `--setup [options]` | Register an X account (setting name, default account, X user name) interactively |
| `--login [--account NAME]` | Open Chrome with the account's dedicated profile so you can sign in to X by hand (waits until you close the window; on macOS, until you quit Chrome with Cmd+Q) |
| `--post-guard status` or `clear [--account NAME \| --user NAME]` | Check and clear the posting pause |
| `--rejection-log on [--days N] \| off \| status \| show \| clear` | Time-limited local log of redacted X rejection text (off by default) |
| `--update-apply` | Apply a downloaded update when no other Plumivox process is running (run at logon) |
| `--uninstall-setup [--apply]` | Remove the Setup installation's registrations (check the plan first, then add `--apply`) |
| `--version` | Show the version |
| `--help` | Show the usage in your language |

Options of `--setup`:

| Option | Purpose |
| --- | --- |
| `--check` | Check the settings, the profile folder, and the Chrome location locally. Chrome is not started and there is no network access |
| `--login` / `--no-login` | Sign in right after adding the account, or only show how (default: ask) |
| `--settings-path <path>` | Use this settings file (an absolute path without links; the Setup install folder is refused) |
| `--account <name>` | Setting name to add (default `main`) |
| `--default-account <name>` | Default account to record when adding |
| `--set-default-account <name>` | Change only the default account |

Exit codes: `--login` returns 0 (signed in as the configured user), 1 (failed or not signed in), 2 (invalid arguments), 3 (a different account, or could not be verified). `--post-guard clear` needs an interactive terminal where you type the shown name (or `all`): 0 success, 1 storage error or a post in progress, 2 invalid arguments, not a terminal, or mismatched input. A setting whose name contains the X user name is saved as `<user>` and must be cleared with `--user`. `plumivox --post-guard`, `--rejection-log`, and the MCP server must share `PLUMIVOX_STATE_DIR`. The display language follows `PLUMIVOX_LANGUAGE` and then your OS (nine languages; MCP tool text stays in English).

Plumivox no longer has the managed-proxy options (`--proxy-daemon`, `--relay-log`, `--prepare-key`, `--private-key-path`, `--api-key`); they are rejected as unknown arguments.
