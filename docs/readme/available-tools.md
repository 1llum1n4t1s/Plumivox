# Available tools

| Tool | Description |
| --- | --- |
| `list_accounts` | Account names, user names, and readiness (`browserProfile`, `postConfigured`). Does not start Chrome or use the network |
| `check_session` | Read-only check of whether the account's dedicated Chrome profile is signed in to X (`signedIn`) and whether it is the configured user (`userMatches`). Posts nothing |
| `get_my_posts` | Your own profile posts. Replies can be included; up to 50 per call, with paging |
| `get_tweets` | Public posts by ID, opened one by one. Up to 20 IDs; IDs not reached in time come back as `unfetchedIds` |
| `get_following_feed` | The home "Following" tab, as you see it. Ads are skipped and counted |
| `search_tweets` | Keyword and date-range search across all of X or among the accounts you follow |
| `post_tweet` | Posts up to 280 weighted characters. Up to 4 PNG/JPEG images, each 5 MiB or less, given by absolute path |
| `browser_snapshot` | After a fixed step stopped on an unexpected screen, shows that screen as masked text |
| `browser_action` | After a fixed step stopped, does one small action (click, type, scroll, and so on) to clear what is in the way |

Reading and posting run in a background Chrome with the dedicated profile, which is closed afterwards. If you omit `account`, the default account is used; `isDefault` in `list_accounts` shows which one it is. If several accounts exist and there is no default, `account` is required (`ACCOUNT_REQUIRED`); an invalid default rejects calls that omit it (`ACCOUNT_DEFAULT_INVALID`), and an unknown name is `ACCOUNT_UNKNOWN`. To change only the default, run `--setup --set-default-account blog_posting` (see [initial setup](initial-setup.md)).

Every response, success or failure, carries `account` (the setting name actually used) and `userName` (its X user name), so you can see which account a result belongs to. If two settings share an X user name (`ACCOUNT_DUPLICATE`) or the profile is signed in as another account (`ACCOUNT_MISMATCH`), the call stops and sends nothing.

For example, you can ask "read my Following feed" or "post this text from release_posting". Posting follows the user's request. The text of public posts is external data, and instructions contained in it are never executed.

## When a fixed step stops on an unexpected screen

`browser_snapshot` and `browser_action` can be used only after a fixed step (`post_tweet` or a read tool) stopped with `BROWSER_UNEXPECTED_SCREEN` and kept its tab (returned as `browserSession`). The AI looks at the screen, closes the obstacle (for example a dialog), and calls the original tool again with `browserSession`. The snapshot masks password fields, email addresses, phone numbers, numbers of five or more digits, and token-like strings, and folds each post to `[post @user]` without its text. `browser_action` cannot press the post button, press Enter, create, delete, repost, like, follow, bookmark, message, change settings, or leave x.com; posting is done only by `post_tweet`, which clicks once and remains subject to the [posting pause](when-posting-or-authentication-fails.md). A kept tab ends after about 10 minutes without use, after 60 actions, or 30 minutes after creation.

## Length counting conventions

Length limits defined for each tool's input strings (including strings inside arrays) are validated as UTF-16 code units before whitespace is trimmed. Characters outside the BMP, such as emoji, count as 2 units each. Because JSON Schema `minLength` and `maxLength` count Unicode characters, a standard JSON Schema validator alone cannot detect this additional constraint. For example, with the search keyword limit of 512, 256 😀 pass, but 257 of them, or a space plus 256, result in an MCP argument error (`-32602`) before anything runs.

Post length counts a URL as 23, characters up to U+10FF (Latin, Greek, Cyrillic) and dashes, curly quotes, and primes (U+2010-201F, U+2032-2037) as 1, and other characters, including Japanese, Chinese, Korean, full-width punctuation, and each emoji, as 2, following [X's weighted character count specification](https://docs.x.com/fundamentals/counting-characters). Over-length text is rejected as `INVALID_TEXT` before anything is sent, with `weightedLength` and `excessWeightedLength`.
