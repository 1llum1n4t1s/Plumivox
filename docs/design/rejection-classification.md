# 拒否理由の分類

[api-reference.md](api-reference.md) の詳細。`src/api_rejection.rs`は、ブラウザが受け取ったX自身の応答（`CreateTweet`と`upload.x.com`）の拒否を、生のmessage・code・request IDを返さず固定名の分類（`rejectionReasons`）だけへ変換する。文面の一致では分類せず、数字のコードとHTTP状態だけから付ける。

## 分類名

`automation_suspected`・`daily_limit`・`rate_limit`・`account_locked`・`account_suspended`・`authentication`・`session_mismatch`・`duplicate`・`text_too_long`・`media`・`unknown`。数字のコードの対応は慣例に基づく候補で、実際のXがその形で返す保証は未確認である。投稿IDが確認できない結果は、分類ではなく`POST_UNCERTAIN`で表し、投稿が作成された可能性があるため再送せず、利用者が照合する（冷却は付けない。冷却ガードと`nextStep`は旧来の名前`post_id_missing`も`POST_UNCERTAIN`と同じに扱うが、今のコードは付けない）。

## Xのコードの読み取り

X自身の応答の本文（`CreateTweet`は2xxで`errors[]`があるものと4xx、`upload.x.com`は拒否と判定されたもの）から、最上位の`code`と`errors[].code`（整数か6桁以下の数字の文字列。8件まで）を読み、次の表で分類する。ブラウザ経由ではXの本文は全てX自身のものなので、HTTP状態が4xxの本文のコードも読む。

| コード | 分類 |
| --- | --- |
| 226 | `automation_suspected` |
| 344・185 | `daily_limit` |
| 187 | `duplicate`（冷却ガードでは冷却もstrikeも付けない） |
| 186 | `text_too_long` |
| 326 | `account_locked` |
| 64 | `account_suspended` |
| 88 | `rate_limit` |
| 32・215 | `authentication` |
| 89・353 | `session_mismatch` |
| 324 | `media` |

コードによる分類が1つでもあれば`rejectionReasonSource`は`x_code`、無ければHTTP状態から付け（429は`rate_limit`、401は`authentication`、それ以外は`unknown`）`x_http_status`とする。Xの応答の文面（`message`）は分類に使わない。

## 応答に足す欄

`xHttpStatus`（Xの応答のHTTP状態）、表にあるコードの`xErrorCode`（最初の1つ）、そして`xRejected: true`を、Xが返した拒否には必ず足す。`xRejected`は、分類が`unknown`でもXが拒否した事実を冷却ガードが扱えるようにするための印である。表にない生のコードは応答に出さず、拒否記録の`xCodes`にだけ残す。拒否文面を[記録](rejection-log.md)したときだけ`rejectionTextRecorded: true`を足し、文面自体は返さない。`POST_UNCERTAIN`（5xx・応答なし・IDなしなど）はXが拒否したと言い切れないので、`xRejected`を付けない。
