# AIの汎用操作と固定手順の再開

[DESIGN.md](../../DESIGN.md#ブラウザ操作) の詳細。通常の投稿・読み取りは固定の手順だけで動く。固定手順が想定外の画面で止まった後に限り、AIが`browser_snapshot`・`browser_action`で障害（たとえば予期しないダイアログ）をどかし、元のツールを呼び直して続けられる。ブラウザ全般は [browser.md](browser.md)、境界は [security.md](security.md#ブラウザ操作と汎用操作の境界)、禁止・伏字・再開条件の詳細は [interactive-action-limits.md](../agents/interactive-action-limits.md) を参照する。

## 使える条件とセッション

- 使えるのは、固定手順が`BROWSER_UNEXPECTED_SCREEN`で止まりタブを残したとき返す`browserSession`（`bs_`と32桁の16進。推測できない）を持つ間だけ。無い・期限切れ・閉じられた場合は`BROWSER_SESSION_INVALID`で、Chromeを起動しない。
- セッションはMCPプロセスのメモリにだけあり、設定名（アカウント）と元のツール（`post_tweet`・読み取り4ツール）に結び付く。別のアカウント・ツールからは使えない。止まった時点の画面のパスと、投稿なら本文・添付（画像か動画）のハッシュも持つ。
- 寿命：無操作10分、同時に4セッション（超えたら一番古いものを閉じる）、1セッション60操作、作成から30分。タブの片付けは [browser.md](browser.md#タブの寿命)。
- クリックの後に止まった投稿（`POST_UNCERTAIN`）にはセッションを渡さない。クリック前の失敗（`postAttempted:false`）だけが持つ。
- 冷却中（`POST_COOLDOWN`）は`browser_snapshot`も`browser_action`も断る。`action=close`（Xへ何も送らない）と定期の片付けだけは許す。

## 2つのツール

- **`browser_snapshot`**：参照番号（`ref`）付きの画面構造を返す。1項目1行で`[ref] 役割 "名前" {状態} (領域) -> パス`、最大300項目、先頭に`page: <host><path>`。refは呼び出しごとに振り直す。何も押さず、入力せず、変えない。
- **`browser_action`**：`click`（ref）・`type`（refと本文）・`key`・`scroll`（up/down）・`back`・`close`。操作の直前に画面を集め直し、refが同じ要素を指すか確かめる（変わっていれば`BROWSER_REF_STALE`で、snapshotからやり直す）。操作後に画面が変われば更新し、許可外の場所へ出たら終了する。**移動先を指定するnavigateは作らない**。
- 再開は、元のツールを`browserSession`付きで呼び直す。読み取りは最初から読み直し、投稿は`submitRef`を併せて渡す。

## 禁止リスト

押せない要素（投稿・返信・いいね・フォロー・DM・アカウント切り替えなど）、許可するキーと入力欄、操作できる場所を`select.rs`の判定に集め、操作の直前に掛ける。拒否は`BROWSER_ACTION_FORBIDDEN`（場所の違反は`BROWSER_OFFSITE`）で、何も実行しない。一覧は [interactive-action-limits.md](../agents/interactive-action-limits.md#禁止リスト)。

## 投稿の再開（submitRef）

投稿ボタンを押すのは冷却ガードの下の`post_tweet`だけ。`/home`でクリック前に止まった`post_tweet`が返す`browserSession`と`submitRef`を付けて（`/home`以外で止まったときは`submitRef`を返さず、閉じて最初から呼び直す。残したタブがログイン画面へ移っていれば`SESSION_REQUIRED`、人間チェックなら`HUMAN_CHECK_REQUIRED`でセッションを終える）、同じ本文・同じ画像か動画で呼び直す。通常と同じ順序で冷却ガードを通り、クリックは1回。セッション・内容・場所・投稿欄などの7条件のどれかが外れれば、クリックも添付の送信もせず止まる。ファイルを選んだ後に止まった投稿はタブを残さず、添付済みの投稿欄は再開しない。[条件](../agents/interactive-action-limits.md#投稿の再開submitref)。

## 伏字

`snapshot.rs`が返す前に、投稿本文をarticleごと畳み、password・メール・電話・数字・トークン状の文字列を置き換え、hrefはパスだけにし、長い文字列を切る。返す文字列は信頼できない外部データで、ツール説明にも書く。規則を変えるときはreviewerの審査とE2Eが必須（[security.md](security.md)）。[規則](../agents/interactive-action-limits.md#伏字)。

## 設計判断

- **固定手順が止まった後だけ**：最初からAIが画面を操作すると、投稿や設定の変更をAIの判断に委ねる。止まったときだけに限れば、障害のどかしに範囲を絞れる。
- **navigateを作らない**：URL指定の移動は禁止パスの迂回路になる。画面内のリンクを押し、押せる先は許可された場所に限る。
- **投稿は`post_tweet`に戻す**：クリックを冷却ガードと本文照合の下の1か所へ集め、汎用操作が投稿の経路にならないようにする。
- **未確認**：Xの実DOM（9言語の表示名・`data-testid`・パス）は変わりうる。禁止リストは名前表とtestidの両方を見るが、実サービスでの網羅は証明していない。漏れる操作が見つかったら表を足す。
