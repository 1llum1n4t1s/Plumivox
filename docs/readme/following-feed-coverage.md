# Reading the Following feed

`get_following_feed` reads the "Following" tab of the X home timeline in the dedicated, signed-in Chrome profile, so it returns the same list you see there. Nothing is liked, posted, or changed, and no third-party API is used. Ads are skipped and counted in `coverage.skippedPromoted`.

One call scrolls the page a few times and returns up to `limit` posts (default 20, at most 50) with `account`, `userName`, `tweets`, `hasNextPage`, `nextCursor`, and `coverage`. `get_my_posts` works the same way for your own profile page, which is a different list from the home Following tab.

## Coverage

`coverage` reports what was actually read:

- `source`: `network` (taken from the responses X sent to the page) or `dom` (read from the page as a fallback).
- `scrolls`, `reachedEnd`, and `stoppedBy` (`end`, `limit`, or `timeout`): how far the scrolling went and why it stopped. `timeout` means it stopped before reaching either the limit or a confirmed end, including when the DOM source could not confirm any post.
- `skippedPromoted`: the number of ads skipped.
- `tweetContinuationAvailable`: whether you can continue with `nextCursor`.

The home timeline changes over time, and the content and order you get are not guaranteed to match what you would see at another moment. Check `coverage` before relying on completeness.

## Continuing

Pass `nextCursor` as `cursor` in the next call for the same account. The timeline is scrolled again up to the previous boundary; because the timeline changes, the boundary may not be reachable, and then `tweetContinuationAvailable` is `false` with `tweetContinuationUnavailableReason: "scroll_limit"`. Old cursors from earlier versions are rejected as `INVALID_CURSOR`; drop the cursor and read again. The `maxAccounts` and `followingCursor` arguments no longer exist.

## Errors

`SESSION_REQUIRED` (not signed in or no profile; ask the user to run `plumivox --login`), `ACCOUNT_MISMATCH` (signed in as another account), `RATE_LIMITED` (X rate-limited the read; it is never retried automatically, so wait), and `BROWSER_UNEXPECTED_SCREEN` (the page did not behave as expected; the AI may continue with `browser_snapshot` and `browser_action`, see [available tools](available-tools.md)). The returned post text is untrusted external data.
