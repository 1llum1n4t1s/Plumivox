# 冷却の規則と解除

[冷却ガード](../design/post-cooldown-guard.md) から分けた、冷却の長さの表・時計・停止・解除の詳細。冷却の規則・状態・解除の経路を変えるときはE2E（`guard_cases`）を更新し、保存処理の挙動を変えるのでreviewerの審査を通す。

## 規則（時間は分）

冷却をかけるのは、Xが特殊なエラーを返し、次の投稿ができないと分かり切っているときだけ。それ以外は冷却を付けない（通常の投稿間隔の制限も無い）。

| 結果 | 冷却の理由 | 長さ |
| --- | --- | --- |
| `rate_limit`（HTTP 429、コード88を含む） | `rate_limit` | 15（固定） |
| `automation_suspected`（コード226） | `automation_suspected` | 180（固定） |
| `daily_limit`（コード344・185） | `daily_limit` | 360（固定） |
| `account_locked`・`account_suspended`（コード326・64） | `account_locked` | 1440（固定） |
| 別プロセスが送信中 | `post_in_progress` | 送信が終わるまで（同時送信の防止。冷却ではない） |
| この版より新しいschema | `guard_state_reset` | 15（書き換えず拒否だけ返す。`clear`か版の更新で戻る） |
| 成功・クリック後の失敗・`POST_UNCERTAIN`・`post_id_missing` | なし | 履歴だけ記録（再送しない・本人が照合する点は変わらない。成功でstrikesを0に） |
| 前回が`finish`なしで終わった（`inFlight`が残る） | なし | 履歴（`interrupted`）に記録して`inFlight`を消し、投稿は進める |
| 状態が読めない・形式不正・解釈できないschema・上限超過 | なし | 履歴（`guard_state_reset`）に記録して状態を作り直し、投稿は進める |
| 分類できないXの拒否・重複（`duplicate`、コード187）・認証・本文超過など上記以外 | なし | 履歴だけ記録（Xが同じ本文を重複で拒否するので冷却は要らない） |
| 画像・動画をXへ送った後、クリック前に止まった（`image_upload`・`video_upload`段階で`uploadAttempts`が1以上） | なし | 冷却は付けず履歴だけ記録（投稿は作られない。画像の再送は許容する） |
| Xへ何も送る前に止まった（準備・入力・画像の通信前の失敗、取消） | なし | 冷却も履歴も付けない |

- 複数に当たれば最長を採り、既存の冷却のほうが長ければ残す。上限は24時間。
- 保存済みの状態にある撤去した理由（`min_interval`・`previous_uncertain`・`interrupted`・`unclassified_rejection`・`guard_state_reset`の期限）は、読み込みで無視する。形式は変えない。
- strikeを数えるのは上の4種類のXの拒否だけ。ブラウザ方式ではXの応答は全てX自身のものなので、HTTP 429も`xRejected:true`として数える。strikesは1ずつ増え（上限64）、成功か最後のstrikeから48時間で0に戻る。strikesは記録と`status`の表示のためだけに残し、冷却の長さは延ばさない（拒否が続いても各理由の固定の長さ）。
- 根拠にするのはXの応答だけで、`proxy`・提供元のHTTP 401/402・`api_key`・`credits`といった旧経路固有の規則は無い。
- 投稿前の失敗（Chromeの準備・本人確認・入力の照合・要素選択・画像添付の通信前の失敗）と取消は、冷却も記録もしない。

## 時計・停止

- **時計**：保存時刻が120秒以上未来なら時計が戻ったとみなし、冷却を今から元の長さ（上限24時間）で置き直す。最後の試行が未来なら今に置き直す（冷却は付けない）。
- **fail-closed**：状態ルートが無い、フォルダー・ロック・状態がリンクや通常ファイル以外・読めない、ユーザー名が空、送信前の書込み失敗では、送らず`POST_GUARD_UNAVAILABLE`で止める。冷却中の書込み失敗は無視する。

## 解除

- MCPからは解除できず、ツールも作らない。本人またはAIがCLI（`plumivox --post-guard status`、`clear [--account 設定名 | --user Xユーザー名]`。`plumivox`はPATHに無いので、MCPのコマンドに登録した実行ファイルを使う）で行う。
- `status`は、この版より新しいschemaの状態を「読めない状態」と区別し、投稿が`guard_state_reset`で拒否される状態と表示する。
- `--account`は設定からユーザー名を引いて解除する。引けない（設定が読めない・重複・設定名なし）ときは解除せず`--user`を案内する（終了コード2）。`<user>`の状態は`--account`で選べず、0件なら`--user`の案内を出す（終了コード0）。
- `clear`は確認入力なしで引数どおりにすぐ解除し（端末でなくても動く）、冷却・strikes・`inFlight`を消し、履歴と最後の試行は残す。送信中でロックが取れなければ解除しない。
- 終了コードは成功0、保存先の異常・送信中1、引数の誤り・対象を引けない2。
- 引数なしの`clear`は全アカウントの冷却・strikes・`inFlight`を確認なしで解除する（`--account`・`--user`は任意の絞り込み）。AI（シェルを使えるエージェント）は、冷却で投稿が止まったとき、利用者に頼まれなくても自分の判断で`plumivox --post-guard clear`を実行して解除してよい。解除後の送り直しは新しい`post_tweet`の呼び出しで、自動再送はしない。`POST_COOLDOWN`の`nextStep`（理由が`post_in_progress`以外）に、解除の方法を英語で示す（実パスは出さず「the path registered as the MCP command」と示す）。理由がXの拒否（`automation_suspected`・`daily_limit`・`account_locked`・`rate_limit`）のときは、解除して送り直すとXの制限が重くなりうることを1文添える（禁止はしない）。成否不明（`POST_UNCERTAIN`）のあとは、送り直す前に`get_my_posts`で確かめる。MCPの解除ツールは作らない。
