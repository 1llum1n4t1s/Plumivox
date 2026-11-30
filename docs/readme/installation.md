# Installation

## Windows: install with Setup (recommended)

1. Download and run [PlumivoxApp-win-Setup.exe](https://plumivox-updates.kagayoi.com/velopack/PlumivoxApp-win-Setup.exe). It installs per user and does not require administrator rights. Setup is code-signed by the author (`Open Source Developer Yuichiro Shinozaki`).
2. It installs to `%LOCALAPPDATA%\PlumivoxApp\current\plumivox.exe`, and if the `claude` and `codex` CLIs are on PATH, it automatically registers the MCP server `plumivox` (argument `--stdio`) with Claude Code (per user) and Codex. If the CLIs were not found, install them later; registration happens at your next logon or when you launch Plumivox from the Start menu.
3. Follow the on-screen guidance shown right after installation: run `"%LOCALAPPDATA%\PlumivoxApp\current\plumivox.exe" --setup` in a terminal to complete the [initial setup](initial-setup.md), which includes signing in to X in Chrome. Claude Code and Codex can use Plumivox from new sessions.

## Install as a plugin (macOS / legacy method)

Use this method on macOS (Apple Silicon) until Setup distribution starts; it also continues to work on Windows.

Install from the latest commit on `main` of the GitHub repository. It does not reference your development clone and is not pinned to a tag or commit SHA.

```powershell
codex plugin marketplace add https://github.com/1llum1n4t1s/Plumivox.git --ref main
codex plugin add plumivox@plumivox-local
```

`plumivox-local` is the marketplace identifier. Because the plugin bundles `dist/plumivox.exe` for Windows x64 and `dist/plumivox` (ARM64) for Apple Silicon Macs, you do not need to install dependencies or add MCP settings manually. Development CI stores the verified artifacts in Cloudflare R2; the [artifact storage and retrieval procedure](../distribution.md) is for developers, and plugin users need no R2 settings.

To update, fetch the latest state of `main`, then restart Codex to load it. Check the version under `installed` in the list; do not run `add` again for an installed plugin.

```powershell
codex plugin marketplace upgrade plumivox-local
codex plugin list --marketplace plumivox-local --json
```

For how to register and update from GitHub, see the [Codex plugin documentation](https://developers.openai.com/plugins/build/plugins#add-a-marketplace-from-the-cli).

## Updates and uninstall (Windows Setup)

Updates are automatic. While the MCP server is running, it downloads new versions from R2 (`https://plumivox-updates.kagayoi.com/velopack/`) and applies them at computer logon, only when Plumivox is not running; if it is running, the update waits for the next logon and nothing is force-terminated. The signer is verified before applying. To disable automatic updates, set `%LOCALAPPDATA%\Kagayoi\Plumivox\app-update\app-update.json` to `{"auto_update": false}`. Activity is logged to `app-update.log` in the same folder.

To uninstall, select Plumivox under Settings > Apps. This removes only the Claude Code and Codex `plumivox` registrations that point to this installation and the logon update registration. The settings and profile data folder (`%LOCALAPPDATA%\Kagayoi\Plumivox`, which includes the dedicated Chrome profiles) is kept, and so is the `plumivox` server in Toolport, which you remove yourself. To remove only the registrations beforehand, check the plan with `plumivox.exe --uninstall-setup` and run it with `--uninstall-setup --apply`.

## Migrating from the plugin to Setup

Setup replaces a same-named `plumivox` registration that points to the old plugin's `dist` or similar with one that points to the install location. The MCP server provided by the plugin itself (`plumivox@plumivox-local`) is a separate registration, so to avoid starting Plumivox through two routes, turn it off or remove the plugin: in Codex add `enabled = false` as shown below (or remove the plugin); in Claude Code, disable or uninstall it from `/plugin`. Codex prefers a same-named registration over the plugin's MCP, but Claude Code may start both.

Setup never edits the Codex or Claude Code settings or Toolport registrations; it only warns (in the guide shown when you launch Plumivox, in `app-update.log`, and as `legacyPlugins` in `app-update\setup-registration.json`).

## Using Plumivox via Toolport

You can register only the MCP server with Toolport. Plumivox does not modify Toolport registrations, so add this stdio server yourself. Do not use a development clone or a versioned install cache.

- Name: `plumivox`
- Command: Setup version: `%LOCALAPPDATA%\PlumivoxApp\current\plumivox.exe` (expanded; `current` stays the same across updates; do not copy the executable elsewhere, because a copy is never updated). Plugin version: `<fetched root>/dist/plumivox.exe` (Windows) or `<fetched root>/dist/plumivox` (macOS), where the root is shown by `codex plugin marketplace list` for `plumivox-local`
- Arguments: `--stdio`
- Working directory: your home directory
- Request timeout: 300000 milliseconds (browser reads can take a while)

Enable it in the Toolport profile Codex uses, confirm the 9 tools with `toolport_search_tools` using `server="plumivox"`, call `list_accounts`, then disable the direct connection. For the plugin version, keep the plugin enabled for its setup skill and add this to Codex's `config.toml`, then restart Codex:

```toml
[plugins."plumivox@plumivox-local".mcp_servers.plumivox]
enabled = false
```

To update the plugin version, first disable `plumivox` in Toolport so the executable is not locked, run `codex plugin marketplace upgrade plumivox-local`, and re-enable it.

### Skipping the direct registration (Setup version)

Per client (Claude Code `~/.claude.json`, Codex `~/.codex/config.toml`), Setup skips the direct registration only when the Toolport gateway is registered and exists, and the Toolport registry has an enabled server in that gateway's profiles whose `command` file name (case-insensitive, without `.exe`) is `plumivox` and which launches with `--stdio`. When this cannot be determined, Setup registers directly. Setup never re-adds clients you removed or servers you disabled in Toolport, and it never removes direct registrations: if you added Toolport later, remove them with `codex mcp remove plumivox` and `claude mcp remove plumivox --scope user`.

If that Toolport server launches a different executable than this Setup's (an old plugin `dist`, a copy, and so on), Setup still skips the direct registration but warns in the launch guide and `app-update.log`. Point the command to `%LOCALAPPDATA%\PlumivoxApp\current\plumivox.exe`; the warning goes away at the next start. For Codex, the direct registration is what suppresses the old plugin's MCP, so if Setup skips it and the old plugin is still enabled, Plumivox can start twice; disable or remove the plugin.

Set `mcp_registration` in `app-update\app-update.json` in the data folder:

| Value | Behavior |
|---|---|
| `auto` (default) | Skip when Toolport serves Plumivox. |
| `direct` | Always register directly. |
| `off` | Never add registrations automatically; uninstall still removes them. |
