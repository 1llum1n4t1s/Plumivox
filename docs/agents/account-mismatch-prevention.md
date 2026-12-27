# 複数アカウントの取り違え防止

[security.md](security.md) と [設計](../design/security.md#複数アカウントの取り違え防止) から分けた詳細。アカウントが複数あるとき、別のアカウントへ投稿する・別のアカウントの結果を渡すことが最大の事故になる。次の仕組みを重ねて防ぎ、どれも弱めない。

- **ユーザー名の比較（`config::user_key`）**：前後の空白を外し、先頭の`@`を1個だけ外して、ASCIIの小文字にする（`@@user`は`@user`のままで、不正な別の値）。設定・`--setup`の重複判定・`claim_session`・`--post-guard clear`は、すべてこの関数だけで比べる。
- **設定の重複（`ACCOUNT_DUPLICATE`）**：同じユーザー名（`user_key`で同じ）、または大文字小文字だけが違う設定名の組があれば、アカウントを使うツールは、設定名を明示していても通信前にこのコードで拒否する。`list_accounts`は拒否せず、`warnings`に`{code:"ACCOUNT_DUPLICATE", message, duplicates:{sameUserName, sameAccountName}}`を付ける（設定名の組だけで、ユーザー名は入れない）。`--setup`は`USER_DUPLICATE`（ユーザー名）・`SETTINGS_EXISTS`（設定名）で拒否し、`--setup --check`は`USER_DUPLICATE_IN_SETTINGS`で示す。
- **全応答に`account`・`userName`**：アカウントを使うツール（`post_tweet`・`check_session`・`login_account`・読み取り4ツール・`browser_snapshot`・`browser_action`）の成功にも失敗にも、選んだ設定名とXのユーザー名を付ける。アカウントを選べなかった失敗には、呼び出しが指定した設定名だけを付ける。
- **プロファイルがユーザー名ごと**：同じプロファイルの中でアカウントを切り替える場面が無い。アカウント切り替え・追加・ログアウトのUI（`SideNav_AccountSwitcher_Button`など。名前も9言語で）は、汎用操作の禁止リストに入れ、押させない。
- **本人確認**：すべてのツールが、操作の前にプロフィールリンクのhrefと設定のユーザー名を照合し、別のアカウントなら`ACCOUNT_MISMATCH`で何も送らない。投稿は、本文の入力前・クリック直前（`require_ready`）にも同じ照合をする。
- **投稿者の照合**：CreateTweetの応答の投稿が設定のユーザー名のものか確かめる。別のアカウントなら成功にせず、`ACCOUNT_MISMATCH`（`postAttempted:true`、`tweetId`・`url`・`nextStep`付き）で返し、削除するかは利用者が決める。自動では再送しない。
- **`claim_session`の照合**：`browserSession`を使う呼び出しは、保存したユーザー名と今の設定のユーザー名（`user_key`）が違えば、そのタブを閉じて`BROWSER_SESSION_INVALID`で拒否する。冷却の確認・操作は保存したユーザー名で行う。
- **`--login`**：窓が閉じた後の1回の本人確認で別のアカウントなら終了コード3（待ち続けない。そのプロファイルのChromeでログアウトしてから再実行する）。別のアカウントのログインを成功にしない（[browser.md](../design/browser.md#ログインcli)）。
- **`--post-guard clear --account`**：設定名から設定のユーザー名を引いて解除する。設定が読めない・重複している・設定名が無いときは、解除せず終了コード2で止まり、`--user`を案内する。
- **記録に書かない**：冷却の状態・拒否記録の`account`は設定名だけで、ユーザー名（とそれを含む設定名）は`<user>`に置き換える。`accountKey`のようなユーザー名由来のキーは状態ファイルにも拒否記録にも書かない。
