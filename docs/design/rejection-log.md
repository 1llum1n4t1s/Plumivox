# 拒否文面の記録

[秘密・保存・ブラウザ操作の境界](security.md)の2つの例外のうちの1つである、Xの拒否文面をローカルに記録する仕組みの詳細（もう1つは[`browser_snapshot`](interactive-recovery.md#伏字)）。

`src/rejection_log.rs`が保存・上限・排他・CLIを、`src/api_rejection.rs`が伏字を担う。`plumivox --rejection-log on [--days N]`（1〜30日、既定7日）で有効化し、期限が切れると自動で記録を止める。`off`・`status`・`show`・`clear`も同じCLIにある。

- **対象**：`post_tweet`で、ブラウザが受け取ったX自身の応答（`CreateTweet`と`upload.x.com`）のうち、拒否と判定されたもの（HTTP 2xxで`errors[]`があるもの、4xx）。読み取り・ログイン・`POST_UNCERTAIN`（5xx・応答なし・IDなし）は記録しない。読む欄は`message`・`msg`・`error`・`error.message`・`detail`・`errors[i].message`（8件まで）に限り、数字のコード（最上位の`code`・`errors[].code`）は`xCodes`に残す。request IDは記録しない。記録が無効なときは、伏字の処理も保存もしない。MCPの応答に`rejectionTextRecorded: true`を足すのは、最終エラーと段階が一致する1件を記録できたときだけで、別の段階の記録や、その後の記録なしの失敗には付けない。
- **記録の形（schema 2）**：`schema`・`recordedAt`・`plumivoxVersion`・`os`・`tool`・`account`・`stage`（`post_creation`か`image_upload`・`video_upload`）・`endpoint`（`CreateTweet`か`upload.x.com`）・`postAttempted`・`httpStatus`・`code`・`rejectionReasons`・`rejectionReasonSource`・`xErrorCode`・`uploadAttempt`・`weightedLength`・`imageCount`・`videoCount`（動画の投稿だけ）・`bodyKeys`・`xCodes`・`texts`（`field`・`text`・`truncated`）・`textDropped`・`redactions`（種類ごとの置換回数）。本文・Cookie・要求ヘッダー・media_idは入れない。`account`は設定名だけで、Xユーザー名と大文字小文字を無視して一致するか、既知の値を含むときは`<user>`に置き換える。**ユーザー名から導いたキー（`accountKey`など）は書かない**。旧方式のschema 1の行が残っていても同じファイルに追記し、閲覧は行をそのまま出すので読めなくなることはない。
- **伏字の順**：①制御文字と空白を整え、全角の英数字・記号を半角にし、ハイフン類を`-`にする（正規化）→②既知の値（本人のユーザー名など）と投稿本文の完全一致を伏せる→③本文と共通する10文字以上の断片を伏せる→④パターン（URL→メール→`key=value`の秘密→IPv4→`host:port`→電話→`@ユーザー名`→トークン状の文字列→5桁以上の数字）を種類別の印に置き換える→⑤1欄500文字で切る→⑥伏字の後に既知の値や本文の断片が残っていれば、その欄の文面を捨てる（`textDropped`）。順序は、先の規則が後の規則の取りこぼしを防ぐように決めてあり、変えるときはreviewerの審査とE2Eが必須。
- **保存先と保護**：状態ルート（`PLUMIVOX_STATE_DIR`に従う）の`diagnostics\provider-rejections.jsonl`（JSON Lines。ファイル名は旧方式から変えない）。有効化の状態は同フォルダーの`rejection-log.json`。フォルダー・ファイルは本人限定とし、リンクは拒否し、検査に失敗したら書かない・消さない。書込みは排他を取り、`storage.rs`の保存作法を共有する。排他が取れない1件と、書込みの1秒の上限を超えた1件は捨て、投稿の結果を失敗させない。途中で残った`.rejection-*.tmp`（通常ファイルだけ）は片付ける。
- **上限**：1件14日、200件、256KiB。超えたら古い順に消す。
- **閲覧**：CLIの`show`が標準出力へ出すだけで、MCPツールは作らず、MCPサーバーの標準出力・標準エラーにも出さない。`clear`で記録を消す。
