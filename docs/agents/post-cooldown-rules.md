# 冷却の規則と解除

[冷却ガード](../design/post-cooldown-guard.md) から分けた、冷却の長さの表・時計・停止・解除の詳細。冷却の規則・状態・解除の経路を変えるときはE2E（`guard_cases`）を更新し、保存処理の挙動を変えるのでreviewerの審査を通す。

## 規則（時間は分）

| 結果 | 冷却の理由 | 長さ |
| --- | --- | --- |
| 成功・クリックまで進んだ失敗（`postAttempted`が真。`POST_UNCERTAIN`を含む） | `min_interval` | 5（成功でstrikesを0に。strikeなし） |
| `POST_UNCERTAIN`・`post_id_missing` | `previous_uncertain` | 15 |
| 前回が`finish`なしで終わった（`inFlight`が残る） | `interrupted` | 15 |
| 状態が読めない・形式不正・解釈できないschema・上限超過で作り直した | `guard_state_reset` | 15 |
| この版より新しいschema | `guard_state_reset` | 15（書き換えず拒否だけ返す） |
| 分類できないXの拒否（`xRejected`） | `unclassified_rejection` | 15 |
| `rate_limit`（HTTP 429、コード88を含む） | `rate_limit` | 15×2^(strikes-1) |
| `automation_suspected`（コード226） | `automation_suspected` | 180×2^(strikes-1) |
| `daily_limit`（コード344・185） | `daily_limit` | 360×2^(strikes-1) |
| `account_locked`・`account_suspended`（コード326・64） | `account_locked` | 1440×2^(strikes-1) |
| 画像をXへ送った後、候補なしでクリック前に止まった（`image_upload`段階） | `min_interval` | 5（strikeなし） |

- 複数に当たれば最長を採り、既存の冷却のほうが長ければ残す。上限は24時間。
- strikeを数えるのはXの拒否と分かるときだけ。ブラウザ方式ではXの応答は全てX自身のものなので、HTTP 429も`xRejected:true`として数える。`rate_limit`は常にstrikeで、strikesは1ずつ増え（上限64）、成功か最後のstrikeから48時間で0に戻る。
- 根拠にするのはXの応答だけで、`proxy`・提供元のHTTP 401/402・`api_key`・`credits`といった旧経路固有の規則は無い。
- 投稿前の失敗（Chromeの準備・本人確認・入力の照合・要素選択・画像添付の通信前の失敗）と取消は、冷却も記録もしない。

## 時計・停止

- **時計**：保存時刻が120秒以上未来なら時計が戻ったとみなし、冷却を今から元の長さ（上限24時間）で置き直す。最後の試行が未来なら最小間隔の冷却をかける。
- **fail-closed**：状態ルートが無い、フォルダー・ロック・状態がリンクや通常ファイル以外・読めない、ユーザー名が空、送信前の書込み失敗では、送らず`POST_GUARD_UNAVAILABLE`で止める。冷却中の書込み失敗は無視する。

## 解除

- MCPからは解除できず、ツールも作らない。本人がCLI（`plumivox --post-guard status`、`clear [--account 設定名 | --user Xユーザー名]`）で行う。
- `--account`は設定からユーザー名を引いて解除する。引けない（設定が読めない・重複・設定名なし）ときは解除せず`--user`を案内する（終了コード2）。`<user>`の状態は`--account`で選べず、0件なら`--user`の案内を出す（終了コード0）。
- `clear`は端末での確認入力（対象名か`all`）が必須で、冷却・strikes・`inFlight`を消し、履歴と最後の試行は残す。送信中でロックが取れなければ解除しない。
- 終了コードは成功0、保存先の異常・送信中1、引数の誤り・端末でない・確認の不一致・対象を引けない2。
- シェルを使えるエージェントはCLIや状態ファイルの削除で解除できてしまうため強い防御ではないが、それを理由に解除を試みない。
