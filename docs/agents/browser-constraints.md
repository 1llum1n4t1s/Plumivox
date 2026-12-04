# ブラウザ操作の制約

Chromeの起動・プロファイル・CDP・ページ内スクリプト・投稿手順・読み取り・AIの汎用操作（`src/browser/`・`src/x/`・`src/login_cli.rs`）に関する制約。構造と理由は [設計](../../DESIGN.md#ブラウザ操作)（[browser.md](../design/browser.md)・[interactive-recovery.md](../design/interactive-recovery.md)）を参照する。

- 対応するブラウザはGoogle Chromeだけ。場所の特定（`chrome.rs`）に本番で使える上書き手段を足さない。試験用ビルド（`test-fixture`）は環境変数`PLUMIVOX_BROWSER_TEST_CHROME`の偽Chromeだけを見て、無ければ`BROWSER_UNAVAILABLE`で止め、本物を探さない。
- Chromeは自動化フラグなしで、`--remote-debugging-port=0`と`DevToolsActivePort`で起動し、接続は`ws://`のloopbackだけにする。画面なしは`--headless=new`とユーザーエージェントの書き換え、Windowsは`CREATE_NO_WINDOW`。普段使いのChromeとは`--user-data-dir`を分け、触らない。
- プロファイルはXのユーザー名ごと（`<状態ルート>/browser/<hash>/`）で、秘密と同等に扱う。中身（Cookie・ローカルストレージなど）を読まず、写さず、応答・診断・状態ファイルに出さない。作るのは`--login`とSetupの導入時だけで、投稿・読み取りはプロファイルが無ければChromeを起動せず`SESSION_REQUIRED`で止める。
- 同じプロファイルの起動・接続・1回の操作・閉じる判断は`plumivox-profile.lock`で直列化する（読み取り20秒・投稿30秒で`BROWSER_BUSY`）。共有の常駐プロセスを置かない。投稿手順は1回の`with_page`の中で完結させる。デバッグポートなしで同じプロファイルが開いていたら`BROWSER_PROFILE_IN_USE`で何もせず、`--login`中のChrome（ポートなし）も同じコードで止め、閉じない。
- 操作ごとに自分のタブを開いて閉じ、画面なしで残りのタブが無ければChromeを終える。残すタブは`sessions.json`（`targetId`・プロセスID・期限だけ）に記録し、期限切れ・プロセス消滅は他のプロセスが閉じる。stdioが終わるときは、どの終わり方でも自分の残りタブを閉じる。
- 通信の観測は`x.com`の`/i/api/graphql/<queryId>/<操作名>`と`upload.x.com`の応答だけで、本文は10MiBまで。要求ヘッダー・Cookie・認可の値を読まず、残さない（`cdp-trace.json`にも出さない）。
- ページ内スクリプト（`page_script.js`）は手書きのES2020でビルド工程を持たず、候補を集めてJSONで返すだけにする（例外は、オプション`scrollPostButton`が真のときの、投稿欄の投稿ボタン1つのスクロールだけ。`post_tweet`の確認だけが使い、押す操作ではない）。利用者の入力値をJSの文字列に埋め込まない（引数は`Runtime.callFunctionOn`の`arguments`、文字入力は`Input.insertText`）。article内の本文テキストを持ち出さない。要素の選択は候補がちょうど1つのときだけで、中心が覆われた要素は押さない。
- 固定手順（`post_tweet`）の入力は人の操作に近づける（実装は`src/browser/human.rs`）。手順間に短いランダムな待ち（取消を見る）、クリックの前に複数段のマウス移動、本文は`Input.insertText`を1文字（絵文字・結合文字の並びは1つ）ずつ送り、合計は20秒を上限に長文は間隔を縮める。人間チェックの自動突破・指紋の偽装・自動操作の隠蔽は入れない。試験用ビルドは待ちを既定0にし、`PLUMIVOX_HUMAN_PACE_PERCENT`（0〜100）で割合を指定できる。
- 投稿ボタンのクリックは1回の呼び出しで1回。クリックの直前に`postAttempted`を真にし、それより前の失敗は`postAttempted:false`で記録せず放す。クリックの後はタブを移動・再読込せず、結果は`CreateTweet`の応答で判定する。投稿IDが確認できない結果は`POST_UNCERTAIN`で、成功にしない。画像のアップロードを再試行しない。画像は検証済みのバイト列を状態ルートの一時フォルダーへ写して`DOM.setFileInputFiles`で添付し、終われば消す。
- すべてのツールは、操作の前に本人確認（プロフィールリンクのhrefと設定のユーザー名の照合）を行う。未ログイン・期限切れは`SESSION_REQUIRED`、別のアカウントは`ACCOUNT_MISMATCH`で、何も送らない。AIが読む`nextStep`とツール説明には、利用者が手で実行するサインインのコマンド（`plumivox --login [--account 設定名]`）を書き、黙って諦めずに利用者（サブエージェントなら親）へ必ず伝えるよう求める。AIはサインインを実行しない。`verify_account`を省いて読み取りを呼ばない。
- 読み取りは許可リストの操作名の応答だけを使い、ネットワーク方式を主、DOM方式を本文が取れないときの予備にする。1回20件（最大50）・スクロール最大8回・全体45秒、`get_tweets`は全体90秒。429と「Rate limit exceeded」の画面は`RATE_LIMITED`で再試行しない。cursorはv3（署名なし・全欄を厳密に検証）で、旧v2は拒否する。取得した本文は未信頼データとして扱う。
- AIの汎用操作は、固定手順が`BROWSER_UNEXPECTED_SCREEN`で止まった後だけ使える。禁止リスト（押せない要素・キー・入力・場所・アカウント切り替えUI）は`select.rs`と`x/urls.rs`を正本とし、緩めない。`navigate`相当のツールを作らない。投稿ボタンを押すのは冷却ガードの下の`post_tweet`だけ（`browserSession`・`submitRef`で再開）。禁止リスト・伏字・セッションの寿命を変えるときは、reviewerの審査とE2E（禁止リストがすべて拒否されること、snapshotに本文・passwordの値・クエリが出ないこと）が必須。
- ブラウザ層の変更は、偽Chromeの場面を足してE2Eで確かめる。本物のChrome・本物のプロファイル・x.comには触れない（任意検証の`real_chrome_page_script`は手元のHTMLだけを開く）。Xの実際のDOM（9言語の表示名・`data-testid`・パス）は未確認で、偽Chromeの成功は実サービスでの動作を証明しない。
