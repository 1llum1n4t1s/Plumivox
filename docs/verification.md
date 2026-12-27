# 検証方針

実装前に想定する失敗を以下に定義する。利用者経路はMCPクライアントから独立したネイティブサーバープロセスを呼び出すE2Eで検証する。署名・文字数・OSの保存・CDPの通信・画面構造の判定などの境界はRustテストでも確認し、両方の結果を区別する。

Chromeは、E2Eではすべて偽Chrome（`tests/fake-chrome.rs`、バイナリ`plumivox-fake-chrome`）に置き換える。偽Chromeは`--user-data-dir`に`DevToolsActivePort`を書き、`/json/version`とCDPのWebSocketを提供して、場面（投稿成功・投稿拒否・ログイン壁・別アカウント・想定外のダイアログなど）を再現し、受けたCDPのメソッドを`cdp-trace.json`へ記録する。本物のChrome・本物のプロファイル・x.comには触れない。`cargo test --locked --lib`はChromeを起動せず、外部通信と本物の利用者データを使わない。本物のChromeで手元のHTMLだけを開いてページ内スクリプトなどを確かめる任意の系統（`cargo test --locked --lib real_chrome_ -- --ignored --nocapture`、3件）はあるが、x.comに触れず、必須の5コマンドには含めない。実際のXへの投稿・ログインは、どの検証にも含めない。

macOSの対話セットアップE2EはRustで`libc::openpty`により制御TTYを作り、入力が端末から行われることを確認する。PythonやNode.jsは使わない。Windowsの対話セットアップE2Eは、テストが`AllocConsole`で見えるコンソールを作らず、`CREATE_NO_WINDOW`で起動した子の窓を持たない専用コンソールで入力・コードページ・Ctrl+Cを検証する。`xtask`・`tests`が起動する子プロセスは、Windowsでコンソール窓を出さない。

Windowsの`cargo xtask build`はSigiluneで署名し、本人の発行者・信頼チェーン・タイムスタンプの検証後に配布物を置換する。Sigilune不在・認証・署名・検証の各失敗ではビルドを失敗させ、既存配布物を保持する。`SIGILUNE_EXE`に存在しないパスと失敗終了するfixtureを指定し、実際の`cargo xtask build`が非ゼロ終了し既存配布物のハッシュが不変であることを確認する。通常の`cargo xtask build`で署名済み配布物を生成して`sigilune verify --signer "Open Source Developer Yuichiro Shinozaki"`、Defender個別スキャン、MCP起動で確認する。`build-unsigned`と`ci-distribution-build`単体はWindowsの署名を省く準備物を生成し、配布CIでは後続の署名・`ci-windows-verify-signature`の成功をもって署名済みとする。

`v<版>`タグのpushで起動する配布CIはWindowsとmacOSそれぞれで`cargo xtask check`・`cargo xtask test-e2e`を実行し、並行してfixture機能を含まないWindows x64／macOS ARM64の準備用成果物をビルドして、検証の成功後にR2へ保存する。WindowsのCI成果物は、Sigiluneで署名し、`cargo xtask ci-windows-verify-signature`で本人の署名・タイムスタンプを確認してから保存する。CIの起動・実R2通信は別途実行結果が必要で、ローカルの構文・Rustテストの成功を代用しない。手順は [配布成果物](distribution.md) を参照する。

| R2成果物の失敗条件 | 期待する結果 |
| --- | --- |
| identity・target・設定・引数が不正 | 保存・取得を拒否し、資格情報を表示しない |
| 同じidentityのオブジェクトが存在する | 条件付きPUTで上書きを拒否する |
| 保存が途中で失敗しmanifestがない | 完成済み成果物として取得できない |
| manifestのidentity・ファイル名・サイズ・SHA256が不一致 | 検証に失敗し、取得済みとして扱わない |
| 出力先が既存ディレクトリ | 上書きせず拒否する |

`cargo test --locked --package xtask`でR2の入力・manifest・ハッシュ検証を確認する。実R2の認証・条件付き保存・取得、GitHub提供macOS runnerとCI全体は、実環境で実行するまで未検証として扱う。

## セットアップとログイン

PCセットアップはWindows・macOSともネイティブの`--setup`を対象OSで呼び出して検証する。ログイン（`--login`）は偽Chromeの場面で検証する。想定する失敗は次のとおり。

| 失敗条件 | 期待する結果 |
| --- | --- |
| 別のWindows・macOS利用者が初回起動する | そのOSと利用者の保存先を選び、特定利用者の絶対パスを参照しない |
| 選択済み設定が不正・消失 | 別ファイルへ切り替えず設定エラー |
| 既存のアカウント設定名がある | 上書きを拒否し（`SETTINGS_EXISTS`）、既存情報を保持 |
| 同じXユーザー名（`@`・英字の大小を除く）を別の設定名で登録する | `USER_DUPLICATE`で拒否し、何も変更しない |
| 保存先がリンク・リポジトリ・Codex／Claude Codeのユーザー設定ディレクトリ内、所有者やACL／Unix権限が不適切 | 保存前に拒否し、設定内容を公開しない |
| ユーザー名・既定アカウント・設定名の形式が不正 | ローカルで拒否し、Chromeを起動しない |
| 書込み準備中に設定が変更された | 検出した変更を上書きしない |
| 旧`twitterapi_io`節だけがある | `user_name`と`default_account`だけを`x_accounts`へ写し、旧節と旧節の秘密値は変更・消去・読込みをしない |
| `--setup`で旧形式の引数（`--api-key`・`--prepare-key`・`--private-key-path`）を渡す | `MODE_INVALID`で拒否する |
| `--setup --check` | 設定の形式・アカウントの選択・ユーザー名・重複・プロファイルのフォルダー・Chromeの場所・所有者と権限だけを確認する。Chromeを起動せず、ネットワークにも接続しない |
| `--login`のログイン待ち | CDPなしの普通のChromeを開き、待つ間は接続しない。窓が閉じたら画面なしで1回だけ本人確認し、一致なら終了コード0、未ログインは1、別のアカウントは3（待ち続けない）。同じプロファイルを別のChromeが使用中はエラーで案内する |
| MCPの`login_account` | `--login`と同じ窓（CDPなし）を開いて、窓が閉じるのは待たずに返す。窓が開いている間のほかのツールと2回目の呼び出しは`BROWSER_PROFILE_IN_USE`（追加の起動なし）。窓が閉じた後の`check_session`で本人確認する。標準出力へ何も書かず、資格情報の欄を持たない |
| `--setup`の最後のログインで別アカウントだった | `LOGIN_MISMATCH`で、そのアカウントをログイン済みとして扱わない。プロファイルは消さない |

`tests/setup_e2e.rs`は設定の保存・保持・拒否、保存先の選択、ローカル確認、重複の拒否を検証する。`tests/browser_e2e.rs`は偽Chromeで`--login`の成功・不一致・未ログイン・プロファイル使用中と、MCPの`login_account`（窓を開いて閉じるのを待たずに返す・開いている間の`BROWSER_PROFILE_IN_USE`・閉じた後の`check_session`・プロファイルの新規作成・引き渡し）を検証する。

## 投稿・読み取りとブラウザ

| 失敗条件 | 期待する結果 |
| --- | --- |
| 複数の投稿先があり有効な既定がなくaccountが省略された | アカウント指定を要求し、Chromeを起動しない |
| 64文字を超える設定済みアカウント名 | 一覧に表示した名前をそのまま指定して使える |
| プロファイルが無い、ログインしていない、ログインが切れた | 投稿・読み取りは`SESSION_REQUIRED`で何も送らない（プロファイルが無ければChromeも起動しない）。`check_session`は`signedIn: false`を返し、エラーにしない |
| プロファイルが設定と別のXアカウントでログインしている | `ACCOUNT_MISMATCH`で何も送らず、`check_session`は`userMatches: false`を返す |
| Chromeが無い | `BROWSER_UNAVAILABLE`。本物のChromeを探し直したり、別のブラウザへ切り替えたりしない |
| 同じアカウントのプロファイルを別の操作が使用中、ログイン用の画面ありのChromeが残っている | 待てなければ`BROWSER_BUSY`、操作できないChromeなら`BROWSER_PROFILE_IN_USE`。Chromeを強制終了しない |
| 空の投稿、280の加重文字数を超える投稿 | Chromeを起動する前に拒否。280超の`INVALID_TEXT`だけに`weightedLength`・`maxWeightedLength`（280）・`excessWeightedLength`を付け、空文字・不正文字には付けない |
| URL、日本語、複合絵文字が含まれる投稿 | twitter-textの加重文字数とUnicode 17の複合絵文字の重み2で判定。280は送信し282は拒否 |
| 画像の形式不正、サイズ超過、相対パス、5枚以上 | Chromeを起動する前に拒否 |
| 動画の形式不正・サイズ超過・長さの範囲外・相対パス・画像との併用 | Chromeを起動する前に`INVALID_VIDEO`で拒否 |
| 動画の添付 | 1本を添付し、Xの処理の`succeeded`を見るまでクリックしない。処理の失敗・時間切れは`VIDEO_UPLOAD_FAILED`（`postAttempted: false`）で、再試行しない |
| 4画像の添付 | 事前検証した画像の順序・内容を維持して添付する。添付が完了するまでクリックしない。失敗は`IMAGE_UPLOAD_FAILED`（`postAttempted: false`）で、Plumivoxは再試行しない |
| 画像アップロードの拒否（226など） | 投稿を送らず、Xの数字のコードで分類し、冷却の判定へ渡す |
| 投稿後にXが成功を返し、ツイートIDが分かる | `tweetId`・`url`・`weightedLength`・`confirmedBy`を返す。投稿ボタンを押すのは1回の呼び出しで1回だけ |
| 投稿の応答にIDがない、通信が失敗した、クリック後30秒応答がない、5xx、`CreateTweet`の要求自体が見えない | 成功扱いせず`POST_UNCERTAIN`。クリック後はタブを操作せず、自動再送もしない |
| Xが拒否した（`errors[]`・4xx） | `API_REJECTED`・`API_HTTP_ERROR`に、固定の分類（`rejectionReasons`）と、表にあるコードの`xErrorCode`・`xHttpStatus`・`xRejected: true`だけを付ける。Xの生の文面は返さない |
| 投稿作成段階（`postAttempted`が`true`）の拒否・`POST_UNCERTAIN` | 英語の固定文`nextStep`を付ける。投稿済みの可能性があるものは再送せず数分待って`get_my_posts`で確認する、自動化の疑い・レート制限・1日の上限・ロック・凍結は再送せず本人に伝え、数分以上待つ |
| 投稿前の準備（Chromeの起動・ログイン確認・本文の入力・照合）で失敗した | `postAttempted: false`。冷却を記録せず、ガードを放す |
| 想定外の画面（ダイアログなど）で止まった | `BROWSER_UNEXPECTED_SCREEN`に推測できない`browserSession`を付け、タブを残す。クリック後に止まった投稿（`POST_UNCERTAIN`）にはセッションを渡さない |
| 読み取りでXが429またはレート制限画面を返した | `RATE_LIMITED`。自動で再試行しない |
| `search_tweets`で空キーワード、不正日時、終了日時が開始日時以下 | Chromeを起動せず拒否。開始は含み、終了は含まない |
| `search_tweets`の`scope`が`following` | 検索条件の`pf=on`（フォロー中のアカウントだけ）で読む。キーワードは語句として扱い、検索演算子として扱わない |
| 読み取りの続き（cursor）を別アカウント・別ツール・別の条件、改変、旧形式（v2）で要求する | Chromeを起動せず拒否。続きの位置まで届かなければ`tweetContinuationUnavailableReason: "scroll_limit"` |
| `get_following_feed` | ホームの「フォロー中」タブの内容を最新順で返す（人気順なら最新へ切り替える。切り替えられなければ`BROWSER_UNEXPECTED_SCREEN`）。「おすすめ」へ戻らない。`coverage`に`source`（`network`か`dom`）・`scrolls`・`reachedEnd`・`stoppedBy`・`skippedPromoted`を返す |
| `get_tweets`で時間内に取れないIDがある | 取れた分を返し、残りを`unfetchedIds`に入れる |
| MCP標準出力に診断ログが混ざる | 標準出力はMCP通信だけにする |
| 利用者が操作の途中でMCP要求を中止した | 以降のクリックを送らず、タブを閉じる。投稿ボタンのクリック後は取消しても結果を決めつけない |
| 応答・状態ファイル・標準エラー | Cookie・要求ヘッダー・パスワード・認証コードを含めない。偽Chromeの記録からも確かめる |

読み取りの結果は、ネットワーク（GraphQLの応答）を主に、DOM（表示中の投稿）を予備として取る。どちらでも同じ正規化を通すため、`coverage.source`以外の形は変わらない。

## 複数アカウントの取り違え防止

| 失敗条件 | 期待する結果 |
| --- | --- |
| 2つの設定名に同じXユーザー名（`@`・英字の大小を除く）、または大小だけ違う設定名 | `ACCOUNT_DUPLICATE`で何も実行しない。`account`を指定していても同じ。`list_accounts`は`warnings`で重複を示し、`--setup --check`は`USER_DUPLICATE_IN_SETTINGS`として報告する |
| どのツールを呼んでも | 成功・失敗の応答に、使った設定名`account`とXユーザー名`userName`を付ける |
| あるアカウントのプロファイルで別のアカウントとしてログインしている | `ACCOUNT_MISMATCH`。投稿も読み取りもしない。他のアカウントのプロファイルへは切り替えない |
| `--post-guard clear --account 設定名` | 設定から引いたユーザー名で解除する。設定名がユーザー名を含むために状態が`<user>`のものは選べず、`--user`を案内する |
| 状態ファイル・拒否記録 | 設定名とは別にユーザー名のハッシュ（アカウントキー）を書かない。本文・ユーザー名を含めない |

## 既定アカウントの失敗条件

- 複数登録・既定なしの省略呼出しは`ACCOUNT_REQUIRED`として拒否する。
- 登録済みの`default_account`があれば、読取り・投稿は省略時にその設定名を使う。明示`account`と環境変数`PLUMIVOX_DEFAULT_ACCOUNT`による選択を優先する。
- 空文字・null・文字列以外・未登録名の`default_account`は、省略時に`ACCOUNT_DEFAULT_INVALID`として拒否し、先頭や唯一のアカウントへ戻らない。明示`account`なら指定先を使える。
- `list_accounts`は`default_account`をアカウントとして列挙せず、有効な省略先だけに`isDefault`を返す。選択不能でも一覧は確認できる。
- 設定を更新・再起動しても既定を読み込み、別のアカウントを明示した投稿を既定へ送らない。
- セットアップは初回登録を既定として保存し、既存の有効な既定は保持する。既定だけの変更でも未登録名・保存競合・読込み失敗を拒否し、ほかの設定を変更しない。
- `x_accounts`が無く旧`twitterapi_io`節だけがあるときは、その節の`user_name`・`default_account`だけで同じ選択をする。`x_accounts`があれば旧節は見ない。

## 投稿の一時停止（冷却ガード）

| 失敗条件 | 期待する結果 |
| --- | --- |
| 別プロセスの送信中 | 別のMCPプロセスでもChromeを起動せず、偽Chromeへ要求を1件も送らず`POST_COOLDOWN`（`post_in_progress`）と`retryAfter`を返す |
| 成功した直後、成否不明の後、プロセスを送信中に強制終了した後 | 冷却は付かず、次の`post_tweet`はすぐ送れる（強制終了は履歴に`interrupted`を残して`inFlight`を消す）。自動再送はしない |
| 投稿がXに制限された（自動化の疑い・1日の上限・レート制限・ロック・凍結） | 拒否した投稿のエラーに`cooldownReason`・`retryAfter`を付け、次の`post_tweet`は送らず同じ`retryAfter`の`POST_COOLDOWN`を返す。連続しても各理由の固定の長さのまま延びない（上限24時間）。48時間で数が戻る。x.comの429もXの拒否として数える。成否不明・分類できない拒否・重複（187）は冷却もstrikeも付けず、成否不明は再送しない |
| 画像をXへ送った後、投稿ボタンのクリック前に止まった | 冷却を付けず、`POST_COOLDOWN`にならない（投稿は作られないため。画像は再送される。Xの制限の拒否だけは冷却に数える） |
| 投稿前の準備（Chromeの起動・ログイン確認・本文照合）の失敗 | 冷却も記録もせず、ガードを放す |
| 冷却状態・`--post-guard status`・`clear`の出力 | 本文・ユーザー名・資格情報・Xの文面を含めない。`clear`は確認入力なしで、端末でなくても引数どおりに解除して終了コード0、送信中は解除せず1、MCPからは解除できない。保存先がリンク・不正なら書かず消さず、送信せず`POST_GUARD_UNAVAILABLE`を返す |
| この版より新しいschemaの状態ファイル | 上書きせず、送信せず`guard_state_reset`の拒否だけ返す。それ以外の破損は作り直して履歴に残し、冷却は付けず投稿を進める |
| 同じ投稿を明示的に二度呼び出す | 本文が同じことでは止めない。冷却だけが止める |
| 冷却中の`browser_snapshot`・`browser_action` | `close`以外を拒否する |

接続先の差し替えと失敗注入は`test-fixture`ビルドに限定し、配布実行ファイルへ環境変数などの迂回経路を設けない。投稿の冷却ガードの時間も同じで、本番ビルドは常に有効かつ固定（15分・3時間など）とし、`test-fixture`ビルドだけが環境変数`PLUMIVOX_POST_GUARD_TEST`（1分の長さをミリ秒で指定。未設定・`off`・不正な値はガード無効）で短縮できる。冷却ガードのE2E（`tests/browser_post_cases.rs`）は、隔離した状態ルートで、複数MCPプロセス間の共有・送信中の別プロセス・送信中の強制終了・拒否後の再送停止・冷却中に偽Chromeへ届くCDP要求が0件であること・状態とCLI出力に秘密やXの文面が無いことを検証する。

## 拒否文面のローカル記録

| 失敗条件 | 期待する結果 |
| --- | --- |
| 記録（`--rejection-log`）の有無 | 既定（無効）・期限切れ・`off`では`diagnostics\provider-rejections.jsonl`へ書かず、`rejectionTextRecorded`も付けない。`on`の期間中だけ記録し、MCP応答へは`rejectionTextRecorded: true`だけを足して文面を出さない。`PLUMIVOX_STATE_DIR`の配下に作る |
| 記録する段階 | `post_tweet`の画像・動画のアップロードと投稿作成でXが返した拒否の文面（`errors[].message`）だけを記録する。読み取り・ログインは記録しない |
| 記録の伏字・保持 | 本文・Cookie・要求ヘッダー・資格情報・ID・URL・メール・電話番号を残さず、伏字後に既知の値が残る欄は`text`をnullにする。14日・200件・256KiBを超えたら古いものから消す。`show`はJSON Lines、`clear`で消え、通常ファイルでない・リンクの保存先は書かず消さない |

## 想定外の画面からの続行（browser_snapshot・browser_action）

| 失敗条件 | 期待する結果 |
| --- | --- |
| `browser_snapshot`の返す画面構造 | 投稿の本文・パスワード・メールアドレス・電話番号・5桁以上の数字・トークン状の文字列・URLのクエリ文字列を含めない。1回300項目まで、長い文字列は切り詰める。返す文字列を指示として実行しない |
| 押せない操作（`browser_action`） | 投稿ボタン・返信・リポスト・いいね・フォロー・ブックマーク・DM・削除・課金・設定の操作、`Enter`・修飾キー、投稿欄内のボタン、記事内のボタンは`BROWSER_ACTION_FORBIDDEN`で拒否する。x.com以外・設定・ログイン・課金などのページへの移動は`BROWSER_OFFSITE`で拒否する |
| 入力 | 参照した入力欄にだけ、512文字まで。入力欄に当たっていなければ拒否する |
| 画面が変わった後の古い参照 | `BROWSER_REF_STALE`で、押さずに再度の`browser_snapshot`を促す |
| 期限切れ・閉じたセッション | `BROWSER_SESSION_INVALID`。Chromeを起動しない |
| 投稿の再開 | `post_tweet`に`browserSession`・`submitRef`と、同じ本文・添付を渡したときだけ。本文・添付の照合、投稿欄の文字の一致、押す要素が投稿欄のボタンで覆われていないことを確かめ、ガードの下で1回だけクリックする |
| セッションの寿命 | 無操作10分・4セッション・60操作・作成から30分で閉じる。MCPプロセスの終了でも閉じる |

`tests/browser_interactive_cases.rs`が、偽Chromeの場面（想定外のダイアログ・別ページへの移動・画像送信後の停止など）で検証する。実際のXの画面（9言語の表示名・`data-testid`・パス）への適合は、このE2Eでは確かめない。

## Setup（Velopack）の隔離E2E

`cargo xtask test-setup-velopack-e2e`（Windows）は、`update-feed-test`と`test-fixture`の機能付きで`--version`の表示だけを変えた実行ファイルを2つビルドし、テスト用packId`PlumivoxVelopackTest`の9.0.0・9.0.1を未署名で梱包してから、`tests/setup_velopack_e2e.rs`で本物の`Setup.exe --silent --installto <出力先配下>`を使って検証します。出力先は`PLUMIVOX_SETUP_VELOPACK_E2E_OUTPUT_DIR`（未指定時は一時フォルダーの`Codex/Plumivox/velopack-*`）で、`suite/summary.json`と`suite/velopack-evidence.json`（CLIスタブの呼び出し、Run値、登録状態、診断ログ、本番の値の前後）を読みます。`cargo xtask test-e2e`には含まれないため、別に実行します。

隔離: 子プロセスの`LOCALAPPDATA`・`APPDATA`・`USERPROFILE`・`HOME`・`CODEX_HOME`・`CLAUDE_CONFIG_DIR`・`TEMP`/`TMP`・`PLUMIVOX_SECRETS_FILE`を出力先の配下へ向け、`PATH`は`claude.exe`・`codex.exe`として置いたスタブ（`tests/cli-stub.rs`）とSystem32だけにします。導入先と差し替えた`LOCALAPPDATA`は兄弟のフォルダーです。テスト用梱包はショートカットを作りません。HKCUのRun値`PlumivoxVelopackTest Update`とUninstallの項目だけが一時的に作られ、終わりに本物のアンインストーラーで外します（失敗した場合も残っている導入を外します）。

| 項目 | 期待する結果 |
| --- | --- |
| (1) 新規の導入 | フックで両CLIに`mcp get`→`mcp add ...current\plumivox.exe --stdio`、Run値`PlumivoxVelopackTest Update`、状態`done=[claude,codex]`・`logon=true`・版9.0.0。`browser`フォルダーも作る |
| (2) 既存の同名登録 | 旧`dist`を指すclaudeの登録はget→remove→add、自分を指すcodexの登録はgetだけ |
| (3) フック中の遅いCLI | addを3秒超遅らせると打ち切られて`done`に入らず、登録も残らない。続く`--update-apply`（30秒の上限）でget→addして完了 |
| (4) 変化のない再起動 | `--update-apply`とstdio MCPの起動でCLIの呼び出しが0回 |
| (5) MCPの実行中 | `--update-apply`は`busy`、`--version`は9.0.0のまま。登録されたRun値のコマンドそのもの（`conhost.exe --headless "<exe>" --update-apply`）でも診断ログに`busy`の記録が残る。`conhost --headless`は標準ハンドルを渡されると（パイプでもNULでも）子を道連れにして終わるため、E2Eではログオン時のExplorerと同じく標準ハンドルを渡さない`CreateProcessW`で起動する |
| (6) 長く動く子プロセスだけが残る | 導入先の`plumivox.exe --stdio`だけが残っていれば`busy`。終了後に`applied`、`--version`が9.0.1 |
| (7) 未署名 | テスト用の許可（`PLUMIVOX_UPDATE_ALLOW_UNSIGNED=1`）が無ければ`untrusted`（終了コード2）、版は変わらない |
| (8) 更新後のフック | MCPのremove/addは0回、状態の版が9.0.1、Run値は同じ導入先を指す |
| (9) MCPの同時起動 | 3つ同時に起動しても確認・取得は1回 |
| (10) アンインストール | 自分を指す登録とRun値だけを外し、別の場所を指す登録とデータフォルダー・Chromeのプロファイルは残る |
| (11) stdio | 導入した実行ファイルのMCPがinitializeに成功し、標準出力はJSON-RPCだけ |
| (12) 後片付け | テスト用のRun値・Uninstallの項目が残らず、本番（`PlumivoxApp`・`Plumivox`）のRun値・Uninstallの項目と、本物のClaude Code・Codexの`plumivox`登録が前後で同じ |
| (13) Toolport提供中 | 直接登録を省いて状態に理由を残し、ゲートウェイが消えたら直接登録する |
| (14) 未署名の新版の取得 | 取得の直後に拒否し、`Update.exe`は変わらず、取得物を残さない |
| (15) 引数なしの起動 | 遅い登録の完了を待たずにMCPが応答し、標準入力がすぐEOFでも登録を終えてから終了する |
| (16) `--uninstall-setup --apply`の失敗 | フックより長く待ち、`remove`や`get`の失敗が残れば`incomplete`・終了コード1、再実行で`removed` |

このE2Eの合格は、署名済みパッケージの適用、R2からの実取得、実際のClaude Code・Codex CLIでの登録、macOSでの動作を確かめたことにはなりません。署名者の照合は`cargo test --locked --lib`の未署名拒否と、`PLUMIVOX_TEST_SIGNED_FILE`・`PLUMIVOX_TEST_SIGNED_CN`を指定して`cargo test --locked --lib signed_file_probe -- --ignored`で実行する照合テストで確認します。Run値の単体テストは非公開のapp hive（`RegLoadAppKeyW`）を使い、本物のRunキーに触れません。

## ビルドと実行

開発時だけリポジトリをクローンします。プラグインのインストール元にはこの作業ディレクトリを登録せず、[GitHubの最新mainを参照する手順](../README.ja.md#インストール)を使います。

```powershell
git clone https://github.com/1llum1n4t1s/Plumivox.git
cd Plumivox
cargo fetch --locked
cargo test --locked --lib
cargo xtask build
cargo xtask check
cargo xtask test-e2e
```

開発・CIの基準はRust/Cargo 1.101.0です。PCセットアップ・ビルド・ライセンス生成・E2EもRustで実行するため、開発環境にもNode.js・pnpm・npmパッケージは不要です。`cargo xtask build`はホストOS向けのRust releaseビルドを`dist/`へ配置し、`cargo xtask licenses`はCargoの依存と`third-party/emoji-regex/`のライセンスから同梱文書を生成します。Windowsの正式実行物は`dist/plumivox.exe`、macOSは`dist/plumivox`です。利用者はネイティブ実行ファイルを直接使います。

`xtask build`とE2Eは、Cargoの`compiler-artifact`メッセージが返す実行ファイルを使います。`CARGO_TARGET_DIR`・`CARGO_BUILD_TARGET_DIR`・Cargo設定の`build.target-dir`による出力先を尊重し、既存の`target/debug`・`target/release`から推測して選びません。Windowsの配布ビルドはx64を保証するため、xtaskのMSVC／GNU／GNU LLVM環境に応じて`--target x86_64-pc-windows-msvc`／`--target x86_64-pc-windows-gnu`／`--target x86_64-pc-windows-gnullvm`を明示します。macOS ARM64もaarch64-apple-darwinを明示し、それ以外のビルドとE2Eは`CARGO_BUILD_TARGET`・`build.target`を尊重します。同じバイナリに複数の異なる実行ファイルが返る設定はエラーにします。E2Eのビルド対象は実行環境で起動できるターゲットにしてください。

macOSの正式配布物は、Apple Silicon Mac上でARM64ターゲットを導入して`cargo xtask build`を実行し、`lipo -archs dist/plumivox`で`arm64`単独を確認します。Windows x64ビルド、macOS ARM64ビルド、各OSの実動検証を別々に記録します。クロスビルドだけでUnix権限・セットアップが動作したとは扱いません。

`cargo test --locked --lib`はRustの設定・保存・CDP・画面構造・冷却ガードなどの境界テストを実行します。`cargo xtask test-e2e`は本体の単体テストと、`native_e2e`・`browser_cdp_loopback`・`browser_e2e`（投稿・読み取り・アカウント・汎用操作・`--login`）・`browser_host`・`browser_post_flow`・`setup_e2e`の各E2Eを実行します。WindowsのACL・ネイティブセットアップとmacOSのUnix権限・セットアップを区別し、未実行・skipを成功へ数えません。

`cargo xtask test-setup-e2e`は検証用バイナリをビルドしてから、対象OSのネイティブPCセットアップE2E（`setup_e2e`）を実行します。

E2Eは入力スキーマを拒否する標準MCPエラーと、アプリが返すJSONの業務エラーの両方を確認します。検証結果の `summary.json` と、偽Chromeの`cdp-trace.json`は再現の証拠として保持できます。偽の設定・画像ファイルは検証後に清掃します。

E2E出力先は、本人が管理する信頼できる階層内に指定してください。Windowsでは新規出力先を本人限定の保護DACL付きで作成し、検証中は削除共有を許さないディレクトリハンドルを保持します。保持後にリンク・所有者・DACL・空であることを再確認してから書き込み、既存の親や出力先の権限は変更しません。通常のOS・本人用一時フォルダーの祖先は信頼する前提で、任意の指定先にある共有祖先すべてへの保護を保証するものではありません。

ブラウザ系の失敗1件だけを再確認するときは、`PLUMIVOX_E2E_CASE`に`summary.json`のケース名を完全一致で指定して`cargo test --locked --features test-fixture --test browser_e2e`のように、ケース名を持つE2E（`browser_e2e`・`native_e2e`）を直接実行できます。一致するケースがなければ失敗します。既定の全体検証ではこの環境変数を未指定にし（指定したままの`cargo xtask test-e2e`はエラーになります）、個別再実行の成功を全件成功として扱いません。
