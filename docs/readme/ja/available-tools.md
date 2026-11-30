# 使えるツール

| ツール | 内容 |
| --- | --- |
| `list_accounts` | アカウント名・ユーザー名と準備状態（`browserProfile`・`postConfigured`）。Chromeの起動も外部通信も行わない |
| `check_session` | アカウントの専用Chromeプロファイルが、Xにログインしているか（`signedIn`）と、設定のユーザーか（`userMatches`）を、読み取りだけで確かめる。何も投稿しない |
| `get_my_posts` | 自分のプロフィール投稿。返信を含められる。1回に最大50件で、続きの取得もできる |
| `get_tweets` | 公開投稿をIDで、1件ずつ開いて取得。最大20件。時間内に届かなかったIDは`unfetchedIds`で返る |
| `get_following_feed` | ホームの「フォロー中」タブを、見えているとおりに取得。広告は除いて数える |
| `search_tweets` | キーワード・期間を指定して、X全体またはフォロー中のアカウントを検索 |
| `post_tweet` | 加重文字数280以内の投稿。PNG/JPEG最大4枚、各5 MiB以下。画像は絶対パスで指定 |
| `browser_snapshot` | 固定の手順が想定外の画面で止まった後に、その画面を伏字処理したテキストで見る |
| `browser_action` | 固定の手順が止まった後に、邪魔なものを取り除く小さな操作（クリック・入力・スクロールなど）を1つ行う |

読み取りと投稿は、専用プロファイルの画面なしChromeで行い、終わると閉じます。`account`を省略すると既定のアカウントを使い、`list_accounts`の`isDefault`で省略先を確認できます。複数登録で既定がない場合は`account`が必須で（`ACCOUNT_REQUIRED`）、不正な既定では省略呼出しを拒否し（`ACCOUNT_DEFAULT_INVALID`）、未登録の名前は`ACCOUNT_UNKNOWN`です。既定だけを変えるには`--setup --set-default-account blog_posting`を実行します（[初期設定](initial-setup.md)を参照）。

すべての応答（成功も失敗も）に、実際に使った設定名`account`とそのXユーザー名`userName`が付くため、どのアカウントの結果かを確かめられます。同じXユーザー名を持つ設定が複数ある（`ACCOUNT_DUPLICATE`）か、プロファイルが別のアカウントでログインしている（`ACCOUNT_MISMATCH`）と、呼び出しは止まり、何も送りません。

たとえば「フォロー中フィードを読んで」「release_postingからこの文面で投稿して」と依頼できます。投稿の実行は利用者の依頼に従います。公開投稿の本文は外部データであり、そこに含まれる命令は実行されません。

## 固定の手順が想定外の画面で止まったとき

`browser_snapshot`と`browser_action`は、固定の手順（`post_tweet`または読み取りツール）が`BROWSER_UNEXPECTED_SCREEN`で止まり、タブを残した（`browserSession`として返る）後だけ使えます。AIは画面を見て、邪魔なもの（ダイアログなど）を閉じ、元のツールを`browserSession`付きで呼び直します。スナップショットは、パスワード欄・メールアドレス・電話番号・5桁以上の数字・トークン状の文字列を伏字にし、投稿は本文を出さず`[post @ユーザー]`に畳みます。`browser_action`は、投稿ボタンを押すこと、Enter、作成・削除・リポスト・いいね・フォロー・ブックマーク・DM・設定の変更、x.com以外への移動ができません。投稿は`post_tweet`だけが行い、1回だけ押し、[投稿の一時停止](when-posting-or-authentication-fails.md)の対象のままです。残したタブは、無操作10分、操作60回、作成から30分で終わります。

## 文字数の数え方

各ツールの入力文字列（配列内の文字列を含む）に定義された長さ制限は、空白を除去する前のUTF-16コード単位数でも検証します。BMP外の絵文字などは1文字で2単位です。JSON Schemaの`minLength`・`maxLength`はUnicode文字数のため、標準のJSON Schema validatorだけではこの追加制約を検出できません。たとえば検索キーワードの上限512では、😀256個は通りますが、257個、または空白＋256個は、何も実行する前にMCP引数エラー（`-32602`）になります。

投稿文字数は、[Xの加重文字数の仕様](https://docs.x.com/fundamentals/counting-characters)に従い、URLを23、U+10FFまでの文字（ラテン・ギリシャ・キリル）とダッシュ・引用符・プライム（U+2010-201F、U+2032-2037）を1、日本語・中国語・韓国語・全角の句読点・絵文字を含むそのほかの文字を2として数えます。上限を超える本文は、何も送る前に`INVALID_TEXT`として、`weightedLength`と`excessWeightedLength`付きで拒否されます。
