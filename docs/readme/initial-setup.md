# Initial setup

Plumivox reads and posts through a Chrome that has a dedicated profile for each account. Setup has two parts: registering the account, and signing in to X yourself in that Chrome. No secret ever goes through the conversation. For the full walkthrough, see the [setup guide](../setup.md).

## 1. Register the account

Run `plumivox.exe --setup` (for the Setup installation, `"%LOCALAPPDATA%\PlumivoxApp\current\plumivox.exe" --setup`; for the plugin, the bundled `dist/plumivox.exe` or `dist/plumivox`). You can also ask Claude Code or Codex to "set up Plumivox" and the bundled `setup-plumivox` skill will guide you. It asks, in order:

1. The account setting name (default `main`). It is a name for the setting, not your X user name.
2. The default account, only when settings already exist and none is the default. The first account becomes the default automatically.
3. Your X user name (without `@`, 1 to 15 letters, digits or underscores).
4. Whether to open Chrome now to sign in (`--login` starts it without asking, `--no-login` only shows how).

The same X user name under a second setting name is refused (`USER_DUPLICATE`), and an existing setting is never overwritten. To change only the default later, run `--setup --set-default-account <name>`.

## 2. Sign in to X

`plumivox --login [--account NAME]` opens a Chrome window with that account's dedicated profile on the X sign-in page. You enter the user name, password, and two-factor code yourself in that window; Plumivox does not connect to the browser while you do, waits with no time limit until you close the Chrome window, and then checks once, headless, that the signed-in account is the configured user. This Chrome is started without a debugging port because X did not accept the phone-number and password verification in a browser that had one. On macOS, closing the last window does not end Chrome, so quit it with Cmd+Q instead. If another Chrome is using the profile, close it and run the command again. The sign-in stays in the dedicated profile.

If you signed in as a different account, `--login` exits with code 3; sign out in that profile's Chrome and run `--login` again. Exit codes: 0 signed in as the configured user, 1 failed or not signed in, 2 invalid arguments, 3 a different account or could not be verified. If the session expires later, run `--login` again.

## 3. Check without posting

`plumivox --setup --check` checks the settings file, the account and user name, the profile folder, the Google Chrome location, and the file permissions. It does not start Chrome, use the network, post, or sign in. To check the sign-in itself, restart your MCP client and ask the AI to call `list_accounts` (`browserProfile` should be `present`) and `check_session`, which should return `signedIn: true` and `userMatches: true`. `check_session` only opens the X home page in a background Chrome and closes it; it posts nothing.

## Where settings live

Only `user_name` and the default account are stored. On Windows the settings file is `%LOCALAPPDATA%\Kagayoi\Plumivox\settings.json`, and on macOS `~/Library/Application Support/Kagayoi/Plumivox/settings.json`. An existing `~/dev/Secret/secrets.json` is used if present, and `PLUMIVOX_SECRETS_FILE` selects another file. See [configuration](../configuration.md) for the precedence rules.

If an earlier version's `twitterapi_io` section exists and `x_accounts` does not, setup copies only the setting names, user names, and default from it. Plumivox no longer uses that section, never reads its secret values, and never deletes it or older files; remove what you no longer need yourself.

## Several accounts

Each account has its own X user name and its own Chrome profile (named from the user name), so sign-ins never mix. Two settings with the same X user name are refused with `ACCOUNT_DUPLICATE` and nothing is sent. If a profile is signed in as another X account, reading and posting stop with `ACCOUNT_MISMATCH`; sign out in Chrome and sign in as the configured user with `--login`.
