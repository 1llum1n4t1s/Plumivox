# 画像の添付とアップロード

[投稿の成否とエラーの追加欄](post-error-fields.md) の詳細。

## 添付

- 検証済みのバイト列（PNG・JPEG、1枚5MiBまで、4枚まで）を状態ルートの一時フォルダー（`uploads`）へ写し、`DOM.setFileInputFiles`で添付する。投稿欄の中の`fileInput`がちょうど1つのときだけ使い、そうでなければ何も選ばずに止まる。
- 添付の完了（待ちは90秒まで）は次がすべて成り立つこと。
  - 投稿欄の添付の入れ物（`data-testid="attachments"`）の中の画像ごとの`role="group"`の枠の数が画像の数と等しい（取り消しボタンは testid が無く名前が言語で変わるので使わない）。
  - 画像ごとの`upload.x.com`の`INIT`→`APPEND`→`FINALIZE`が2xxで終わる。
  - 通信中の要求が残っておらず、投稿ボタンが押せる。

## 失敗と再試行

- **画像のアップロードは再試行しない**。失敗は`IMAGE_UPLOAD_FAILED`（stage `image_upload`、`postAttempted:false`）で、Xが拒否した応答は`x_details`で分類して冷却に数える。
- `uploadAttempts`はXへ実際に送れた画像の枚数（終わった`INIT`と通信中の`INIT`の数）で、ローカルの失敗は0。
- 時間切れでは`uploadWait`を返す。中身は`expected`・`attached`・`finalizedUploads`・`pendingRequests`の数、`postButtonReady`、固定語`postButton`、窓の高さ`windowHeight`、`postButton`が`covered`のときの覆っている要素の識別`typeaheadOpen`（ハッシュタグ・メンションの候補が開いていたかの真偽）、`postButtonCoveredBy`（testidがあればtestid、無ければ「tag role」だけ。本文・URL・テキストは入れない）、投稿ボタンが1つのときだけその`postButtonTop`・`postButtonBottom`（スクロール後のビューポート座標）。URL・本文・応答の中身は入れない。
- `postButton`は`none`（無い）・`multiple`（2つ以上）・`notVisible`（見えない。`postButtonTop`≥`windowHeight`なら窓の下、`postButtonBottom`≤0なら窓の上に外れている）・`disabled`・`covered`（中心が別の要素に覆われている）・`ready`のどれか。

## 投稿ボタンのスクロール

画像のプレビューと長い本文で投稿欄が伸びると、投稿ボタンが窓（`innerHeight`）の外へ出て`page_script.js`の候補から消える。そこで添付の完了の判定とクリック前の確認（準備の最後・送信の直前・再開）では、集める前に投稿ボタン（ちょうど1つのとき）を、窓の端から160px（`POST_BUTTON_MARGIN`）の余白を空けて最小限スクロールする（下端が「窓の高さ−160」より下なら下端がその線に来るまで、窓の上に外れていれば上端が160px下に来るまで。余白の内側なら動かさない）。下端ぎりぎりに寄せると、下端に固定された要素に覆われて押せなくなり（`covered`。本物のXで起きた）、中央に寄せると本文欄が窓の上へ外れるため。それでも中心が`position:fixed`・`sticky`の祖先を持つ要素に覆われるときは、その要素の上端よりボタンの下端が上に来るまで1回だけ追加でスクロールする。スクロールは押す操作ではない。汎用操作（`browser_action`）はこのスクロールを使わず、投稿ボタンを押せない制限も変えない。

本文が`#…`・`@…`で終わると、ハッシュタグ・メンションの候補（typeaheadの`listbox`・`typeaheadResult`）が開き、外側クリック用の透明な全画面の要素（`position:fixed`、testid・role無し）が投稿ボタンを覆う（本物のXで`covered`になった。スクロールの位置とは関係ない）。そこで`type_text`は本文を入力した直後にEscapeを1回送って候補を閉じ、その後の本文の照合で本文が変わっていないことを確かめる。クリック前の確認の直前（準備の最後・送信の直前・再開）にも、候補（`listbox`・testidが`typeahead`で始まる候補）が開いたままなら、Escapeをもう1回だけ送る（ループにしない。`hit`の判定は緩めない）。Escapeは`post_tweet`の`/home`のインライン欄だけで送り、汎用操作（`browser_action`）は送らない。時間切れの`uploadWait`とクリック前に止まったエラーには、候補が開いていたかの真偽`typeaheadOpen`と、押せない理由の固定語`postButton`を返す。
