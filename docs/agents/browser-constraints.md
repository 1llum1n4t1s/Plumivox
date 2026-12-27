# ブラウザ操作の制約

Chromeの起動・プロファイル・CDP・ページ内スクリプト・投稿手順・読み取り・AIの汎用操作（`src/browser/`・`src/x/`・`src/login_cli.rs`）に関する制約。構造と理由は [設計](../../DESIGN.md#ブラウザ操作)（[browser.md](../design/browser.md)・[interactive-recovery.md](../design/interactive-recovery.md)）を参照する。

- 対応するブラウザはGoogle Chromeだけ。場所の特定（`chrome.rs`）に本番で使える上書き手段を足さない。試験用ビルド（`test-fixture`）は環境変数`PLUMIVOX_BROWSER_TEST_CHROME`の偽Chromeだけを見て、無ければ`BROWSER_UNAVAILABLE`で止め、本物を探さない。
- Chromeは自動化フラグなしで、`--remote-debugging-port=0`と`DevToolsActivePort`で起動し、接続は`ws://`のloopbackだけにする。画面なしは`--headless=new`とユーザーエージェントの書き換え、Windowsは`CREATE_NO_WINDOW`。普段使いのChromeとは`--user-data-dir`を分け、触らない。
- プロファイルはXのユーザー名ごと（`<状態ルート>/browser/<hash>/`）で、秘密と同等に扱う。中身（Cookie・ローカルストレージなど）を読まず、写さず、応答・診断・状態ファイルに出さない。作るのは`--login`・MCPの`login_account`とSetupの導入時だけで、投稿・読み取りはプロファイルが無ければChromeを起動せず`SESSION_REQUIRED`で止める。
- 同じプロファイルの起動・接続・1回の操作・閉じる判断は`plumivox-profile.lock`で直列化する（読み取り20秒・投稿30秒で`BROWSER_BUSY`）。共有の常駐プロセスを置かない。投稿手順は1回の`with_page`の中で完結させる。デバッグポートなしで同じプロファイルが開いていたら`BROWSER_PROFILE_IN_USE`で何もせず、`--login`・`login_account`の窓のChrome（ポートなし）も同じコードで止め、閉じない。
- 操作ごとに自分のタブを開いて閉じ、画面なしで残りのタブが無ければChromeを終える。残すタブは`sessions.json`（`targetId`・プロセスID・期限だけ）に記録し、期限切れ・プロセス消滅は他のプロセスが閉じる。stdioが終わるときは、どの終わり方でも自分の残りタブを閉じる。
- 通信の観測は`x.com`の`/i/api/graphql/<queryId>/<操作名>`・`api.x.com`の`/graphql/<queryId>/<操作名>`・`upload.x.com`の応答と、読み取りで開く`x.com`のページのHTMLだけで、本文は10MiBまで。GraphQLの要求のURLは、続きの`cursor`があるかどうかの真偽だけを持ち、値は残さない。HTMLは本人確認の後に開いたものだけを読み、許可した操作名の埋め込みの結果だけを取り出して、ほかは捨てる。要求ヘッダー・Cookie・認可の値を読まず、残さない（`cdp-trace.json`にも出さない）。
- ページ内スクリプト（`page_script.js`）は手書きのES2020でビルド工程を持たず、候補を集めてJSONで返すだけにする（例外は`scrollPostButton`での投稿ボタンのスクロールだけ。このとき投稿欄の本文の欄だけは、窓の外でも本文の照合用に候補へ残す（押す対象にはしない）。詳細は [browser.md](../design/browser.md)）。利用者の入力値をJSの文字列に埋め込まない（引数は`Runtime.callFunctionOn`の`arguments`、文字入力は`Input.insertText`）。article内の本文テキストを持ち出さない。要素の選択は候補がちょうど1つのときだけで、中心が覆われた要素は押さない。
- 固定手順（`post_tweet`）の入力は人の操作に近づける（実装は`src/browser/human.rs`）。手順間の短いランダムな待ち、クリック前の複数段のマウス移動、本文の`Input.insertText`での1文字ずつの送信（合計20秒まで）。人間チェックの自動突破・指紋の偽装・自動操作の隠蔽は入れない。試験用ビルドは待ちを既定0にし、`PLUMIVOX_HUMAN_PACE_PERCENT`（0〜100）で割合を指定できる。
- 投稿ボタンのクリックは1回の呼び出しで1回。クリックの直前に`postAttempted`を真にし、それより前の失敗は`postAttempted:false`で記録せず放す。クリックの後はタブを移動・再読込せず、結果は`CreateTweet`（長文は`CreateNoteTweet`・`createTweetNoteTweetMutation`）の応答で判定する。投稿IDが確認できない結果は`POST_UNCERTAIN`で、成功にしない。画像・動画のアップロードを再試行しない（添付方法は [image-upload.md](../design/image-upload.md)）。
- すべてのツールは、操作の前に本人確認（プロフィールリンクのhrefと設定のユーザー名の照合）を行う。未ログイン・期限切れは`SESSION_REQUIRED`、別のアカウントは`ACCOUNT_MISMATCH`で、何も送らない。AIはサインインを実行せず、`nextStep`の案内は [login-and-identity.md](login-and-identity.md) に従う。`verify_account`を省いて読み取りを呼ばない。
- 読み取りは許可リストの操作名の応答だけを使い、ネットワーク方式を主、DOM方式を予備にする。429と「Rate limit exceeded」の画面は`RATE_LIMITED`で再試行しない。取得した本文は未信頼データとして扱う。件数・時間の上限は [read-and-network.md](read-and-network.md)、cursorは [api-reference.md](api-reference.md#cursorと続きの読み方) を参照する。
- AIの汎用操作は、固定手順が`BROWSER_UNEXPECTED_SCREEN`で止まった後だけ使える。禁止リスト（押せない要素・キー・入力・場所・アカウント切り替えUI）は`select.rs`と`x/urls.rs`を正本とし、緩めない。`navigate`相当のツールを作らない。投稿ボタンを押すのは冷却ガードの下の`post_tweet`だけ（`browserSession`・`submitRef`で再開）。禁止リスト・伏字・セッションの寿命を変えるときは、reviewerの審査と対応するE2E（[testing.md](testing.md)）が必須。
- ブラウザ層の変更は、偽Chromeの場面を足してE2Eで確かめる。本物のChrome・本物のプロファイル・x.comには触れない。Xの実際のDOM（9言語の表示名・`data-testid`・パス）は未確認で、偽Chromeの成功は実サービスでの動作を証明しない。

## 最初の応答が続きのページの判定

ページを開いて最初に届いた応答が続きのページのもの（要求の`variables`に`cursor`がある。POSTで分からなければ、描画されている投稿のどれかが応答に無いとき（同じ投稿がリポスト・固定投稿・会話の親として続きのページにも出るため、一部の一致では決めない。次のページまで描画されていても続きとみなすが、画面から読むので投稿は黙って抜けない。違う投稿が1件しか無ければ5秒待ち、増えなければその1件で決める。応答の中の位置は見ない）。窓の外の投稿も数え、広告は飛ばし、リポストは元の投稿のIDでも照合する。IDを読めないか、全体の期限まで描画されなければ、続きのページとみなす。投稿の無い応答は5秒だけ待ち、画面に投稿が無ければ最初のページとする）なら、最初のページを読めていないので、DOM方式で読む（`cursor`付きの続きでは画面を使わず`scroll_limit`）。ページのHTMLがまだ通信中なら、終わるのを待って埋め込みの結果を先に使う。
