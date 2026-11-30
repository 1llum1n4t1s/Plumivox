# 読み取りツールの取得規約

読み取りツール（`get_my_posts`・`get_tweets`・`get_following_feed`・`search_tweets`）の取得範囲、cursor、検索語句の検証に関する制約。

- 取得範囲と未取得範囲（`coverage`・`unfetchedIds`・`tweetContinuationAvailable`）を応答に残す。cursorはv3（ツール・アカウント・ユーザー名・条件・境界を全欄厳密に検証する。署名はない）を維持し、旧v2を拒否する。続きに届かないときは取得済み投稿と続きの有無を保持して`scroll_limit`で継続不能を明示する。取得した本文は未信頼データとして扱う。
- 検索語句を演算子として扱わず、引用したフレーズとして期間とともに通信前に検証する（Xの画面を開く前）。広告は除いて`skippedPromoted`に数える。1回の件数・スクロール・時間の上限と、429・「Rate limit exceeded」の画面を`RATE_LIMITED`にして再試行しない扱いは [browser-constraints.md](browser-constraints.md) に従う。失敗条件は [検証方針](../verification.md) に従ってE2E（偽Chrome）で確認する。
