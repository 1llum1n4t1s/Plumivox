# 画像・動画の添付とアップロード

[投稿の成否とエラーの追加欄](post-error-fields.md) の詳細。

## 添付

- 検証済みのバイト列（PNG・JPEG、1枚5MiBまで、4枚まで）を状態ルートの一時フォルダー（`uploads`）へ写し、`DOM.setFileInputFiles`で添付する。投稿欄の中の`fileInput`がちょうど1つのときだけ使い、そうでなければ何も選ばずに止まる。強制終了で残った写し（`uploads\upload-*`）は、次の投稿が冷却ガードの排他を取った後に消す（リンクは対象外）。
- 投稿全体はMCPの呼び出しの上限120秒未満に収め、成功後の切断による二重投稿を避ける。起点は呼び出しの開始（ロック待ちより前）で、投稿ボタンを押してよいのは開始から75秒まで。クリック前の各待ち（ロック・Chromeの起動・移動・本人確認・投稿欄・入力・添付）はこの時刻で打ち切り、過ぎていれば押さずに止める（`postAttempted:false`）。コードは、添付の完了の待ちの中で切れた場合だけ`IMAGE_UPLOAD_FAILED`、それ以外は`BROWSER_TIMEOUT`（添付の後なら`stage`は`image_upload`のままで、`uploadAttempts`・記録を保つ）。クリックの後は打ち切らず、応答は30秒待つ。トーストの待ちは開始から110秒までに切り、残りは後始末に使う。再開（`browserSession`+`submitRef`）にも同じ期限を掛ける。
- 添付の完了（待ちは60秒まで。上の期限が先に来ればそこまで）は次がすべて成り立つこと。待ちの各周で、先に溜まった`Network`イベントを空にするまで処理する（`NetworkObserver::pump_queued`、予算2秒。ホーム表示以降に溜まった無関係なイベントの後ろに`upload.x.com`の要求が埋もれて、1周1件の処理では届かなかったため）。
  - 投稿欄の添付の入れ物（`data-testid="attachments"`）の中の画像ごとの`role="group"`の枠の数が画像の数と等しい（取り消しボタンは testid が無く名前が言語で変わるので使わない）。
  - 画像ごとの`upload.x.com`の`INIT`→`APPEND`→`FINALIZE`が2xxで終わる。
  - 通信中の要求が残っておらず、投稿ボタンが押せる。

## 動画（MP4）

- `video`（絶対パス1つ）は`images`と併用できない（Chromeを起動する前に`INVALID_VIDEO`）。ファイルを読む段階で、通常ファイル・64MiB以下・先頭の`ftyp`・`moov`が1つ・映像トラックあり・長さ0.5〜140秒を、外部ツールを使わず箱（box）だけを読んで確かめる（`src/x/mp4.rs`）。長さが0・不明・timescaleが0（断片化したMP4など）は、長さを読めないとして断片化していないMP4への変換を求める。コーデックの判定はXに任せる。
- 添付の経路・期限（クリックは開始から75秒まで、添付の待ちは60秒まで）・再試行しない扱いは画像と同じ。失敗のコードは`VIDEO_UPLOAD_FAILED`、`stage`は`video_upload`。
- 完了条件は画像の条件に加え、Xの処理の終了。`FINALIZE`の応答に`processing_info`があり`state`が`succeeded`でなければ、`command=STATUS`の応答で`succeeded`を見るまで待つ。`FINALIZE`の本文が読めないときは、処理の要否が分からないので完了にしない（`STATUS`の`succeeded`を待ち、無ければ時間切れ）。`failed`はクリックせず失敗にする（`uploadWait.reason:"processingFailed"`）。動画の`uploadWait`には`processingSucceeded`（真偽）が付く。本文は判定だけに使い、応答・記録・診断へ出さない。
- 添付の枠は、入れ物の中の一番外側の`role="group"`だけを数える（動画プレーヤー内の入れ子は数えない）。どの枠にも入っていない`video`は、それ自体を1件と数え（`data-testid`があっても同じ）、そのときは画像も動画も含まない`group`（操作部だけの枠）を数えない。本物のXの動画の枠の構造は未確認。

## 失敗と再試行

- **ファイルを選んだ後はタブを残さない**：`DOM.setFileInputFiles`を呼ぶ添付の段階で止まった投稿は、`upload.x.com`への要求が見えていなくても（`uploadAttempts:0`）`browserSession`・`submitRef`を返さない。再開（`browserSession`+`submitRef`）は、投稿欄に添付が無いときだけ添付して投稿し、添付済みの投稿欄は完了を確かめられないので投稿せずに断る。画像・動画で同じ。冷却の記録は、Xへ送れた数で決める。

- **画像のアップロードは再試行しない**。失敗は`IMAGE_UPLOAD_FAILED`（stage `image_upload`、`postAttempted:false`）で、Xが拒否した応答は`x_details`で分類して冷却に数える。
- `uploadAttempts`はXへ実際に送れた画像の枚数（終わった`INIT`と通信中の`INIT`の数）で、ローカルの失敗は0。
- **早期失敗**：溜まりを処理し終え、添付の枠の数が画像の数と等しく、投稿ボタンが押せるのに、`upload.x.com`への要求（OPTIONSを除く）が1件も見えない状態が猶予（15秒。待ちの上限より長くならない）続いたら、待ちの上限を待たず、クリックせずに`IMAGE_UPLOAD_FAILED`（`postAttempted:false`、`uploadAttempts:0`、`uploadWait.reason:"noUploadRequest"`）で止める。時間切れは`uploadWait.reason:"timeout"`で区別する。要求が1件でも見えたら早期失敗にしない（FINALIZEの成功を完了条件とする設計は変えない）。
- 失敗では`uploadWait`を返す。中身は`reason`、`expected`・`attached`・`finalizedUploads`・`pendingRequests`・`uploadRequestsSeen`（`upload.x.com`への要求を見た数。URLは出さない）の数、`postButtonReady`、固定語`postButton`、窓の高さ`windowHeight`、ハッシュタグ・メンションの候補が開いていたかの真偽`typeaheadOpen`、`postButton`が`covered`のときの覆っている要素の識別`postButtonCoveredBy`（testidがあればtestid、無ければ「tag role」だけ。本文・URL・テキストは入れない）、投稿ボタンが1つのときだけその`postButtonTop`・`postButtonBottom`（スクロール後のビューポート座標）。URL・本文・応答の中身は入れない。
- `postButton`は`none`（無い）・`multiple`（2つ以上）・`notVisible`（見えない。`postButtonTop`≥`windowHeight`なら窓の下、`postButtonBottom`≤0なら窓の上に外れている）・`disabled`・`covered`（中心が別の要素に覆われている）・`ready`のどれか。

## 投稿ボタンのスクロール

画像のプレビューと長い本文で投稿欄が伸びると、投稿ボタンが窓（`innerHeight`）の外へ出て`page_script.js`の候補から消える。そこで添付の完了の判定とクリック前の確認（準備の最後・送信の直前・再開）では、集める前に投稿ボタン（ちょうど1つのとき）を、窓の端から160px（`POST_BUTTON_MARGIN`）の余白を空けて最小限スクロールする（下端が「窓の高さ−160」より下なら下端がその線に来るまで、窓の上に外れていれば上端が160px下に来るまで。余白の内側なら動かさない）。下端ぎりぎりに寄せると、下端に固定された要素に覆われて押せなくなり（`covered`。本物のXで起きた）、中央に寄せると本文欄が窓の上へ外れるため。それでも中心が`position:fixed`・`sticky`の祖先を持つ要素に覆われるときは、その要素の上端よりボタンの下端が上に来るまで1回だけ追加でスクロールする。スクロールは押す操作ではない。汎用操作（`browser_action`）はこのスクロールを使わず、投稿ボタンを押せない制限も変えない。

本文が`#…`・`@…`で終わると、ハッシュタグ・メンションの候補（typeaheadの`listbox`・`typeaheadResult`）が開き、外側クリック用の透明な全画面の要素（`position:fixed`、testid・role無し）が投稿ボタンを覆う（本物のXで`covered`になった。スクロールの位置とは関係ない）。そこで`type_text`は本文を入力した後、本文の最後の語が`#`・`@`・`$`を含むときは候補が開くのを最大0.6秒待ち、Escapeを必ず1回送って候補を閉じ、その後の本文の照合で本文が変わっていないことを確かめる。候補が開いたままのEnterは改行ではなく候補の選択になって本文が変わるので、本文の途中で`#…`・`@…`・`$…`の直後に改行があるときは、Enterの前に候補が開くのを最大0.6秒（待ちの合計は本文全体で8秒まで。画面の確認とEscapeの時間は別に掛かる）待ち、開いていればEscapeを1回送る。候補はさらに遅れて開くことがあるので、クリック前の確認（準備の最後・送信の直前・再開）では、直前に候補（`listbox`・testidが`typeahead`で始まる候補）が開いたままのときか、確認の周回で投稿ボタンが候補に覆われたときに、各段階で1回だけEscapeを送る。添付の完了の待ちでも、候補に覆われたら1回だけ送る。マウスを投稿ボタンへ運ぶ間に開いて当たり判定がずれたときは、候補が開いている場合に限りEscapeを1回送り、画面を確かめ直して当たり判定を1回だけ取り直す（クリックは1回のまま）。いずれもループにせず、`hit`の判定は緩めず、投稿欄の本文をクリック前の確認で照合する。全体の期限は延ばさない。Escapeは`post_tweet`の`/home`のインライン欄だけで送り、汎用操作（`browser_action`）は送らない。時間切れの`uploadWait`とクリック前に止まったエラーには、候補が開いていたかの真偽`typeaheadOpen`と、押せない理由の固定語`postButton`を返す。
