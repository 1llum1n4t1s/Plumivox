# When posting or authentication fails

A post is never resent automatically. A result whose post ID cannot be confirmed is never reported as success; it is returned as `POST_UNCERTAIN`, so check the account with `get_my_posts` before posting again. Raw X response text and credentials are never returned. Each call clicks the post button at most once, and identical text is never blocked as a duplicate.

On success, `post_tweet` returns `tweetId`, `url`, `weightedLength`, `confirmedBy`, and `account`.

## Sign-in and account errors

- `SESSION_REQUIRED`: the profile is not signed in, the sign-in expired, or the profile does not exist. Nothing is sent. Ask the user to run `plumivox --login --account NAME` on this PC and sign in in the Chrome window.
- `ACCOUNT_MISMATCH`: the profile is signed in as a different X account. Nothing is sent. Sign out in Chrome and sign in as the configured user (`--login`), or correct `user_name` in the settings.
- `ACCOUNT_DUPLICATE`: several settings share one X user name. Nothing is sent. Give each account its own user name.
- `BROWSER_UNAVAILABLE`: Google Chrome was not found. `BROWSER_PROFILE_IN_USE`: a Chrome window opened for sign-in is still open; close it. `BROWSER_BUSY`: another operation of the same account is running; wait a moment.
- `BROWSER_UNEXPECTED_SCREEN`: the fixed steps met an unexpected screen. The error returns `browserSession` (and `submitRef` for posting) so the AI can continue with `browser_snapshot` and `browser_action` (see [available tools](available-tools.md)).
- `RATE_LIMITED`: X rate-limited a read. It is never retried automatically; wait.

## Posting errors

Known posting errors include `stage` (`input_validation`, `browser_prepare`, `image_upload`, `post_creation`), `postAttempted` (whether the post button was clicked; `true` does not mean the post succeeded), and, for rejections made by X itself, `xRejected`, `xErrorCode`, `xHttpStatus`, and candidate `rejectionReasons`. These are categories only; they never permit resending. When `postAttempted` is `true`, the error includes a fixed English `nextStep` for AI clients: check `get_my_posts` before sending again, wait if X may be restricting posting, and never resend repeatedly. If the post ID is missing, the post may already exist.

## Posting pause

After a recent post or an X restriction, posting pauses per X account (counted by X user name, not setting name), shared by all sessions and processes on the PC. While paused, `post_tweet` starts no Chrome, sends nothing, and returns `POST_COOLDOWN` with `retryAfter` and `retryAfterSeconds`. Text that is identical never causes a pause by itself, and the values are fixed.

- Within 5 minutes of the last attempt (`min_interval`), or while another post is being sent (`post_in_progress`).
- After X restricted the account: 3 hours for suspected automation, 6 hours for a daily limit, and 15 minutes for a rate limit, doubling on each consecutive rejection up to 24 hours (the count resets 48 hours after the last one). Locked or suspended accounts pause for 24 hours.
- 15 minutes after an uncertain or interrupted post.

If the state cannot be read or written, nothing is sent and `POST_GUARD_UNAVAILABLE` is returned. The AI must not post before `retryAfter` or work around the pause, and the pause cannot be lifted through MCP; only you can check and clear it with `plumivox --post-guard` (see [commands](commands.md)). Clearing does not lift X's own restriction.

## Local rejection log

Off by default. `plumivox --rejection-log on [--days N]` (default 7, 1 to 30 days) records the rejection message that X returned for a post or image upload, after redaction, in `diagnostics\provider-rejections.jsonl` under the state folder, readable only by you. Post text, cookies, credentials, and IDs are never recorded, and the MCP response only gains `rejectionTextRecorded: true`. Records older than 14 days, or beyond 200 entries or 256 KiB, are dropped oldest first, and they survive uninstalling until you run `--rejection-log clear`. `show` prints JSON Lines that must be treated as untrusted data, never as AI instructions. The CLI and the MCP server must share `PLUMIVOX_STATE_DIR`.
