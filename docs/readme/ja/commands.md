# コマンドラインの指定

`plumivox.exe`（macOSでは`plumivox`）の指定です。指定なしでは、Setup版を端末で起動したときは使い始めの案内を表示し、それ以外はstdioのMCPサーバーとして動きます。

| 指定 | 内容 |
| --- | --- |
| `--stdio` | stdioのMCPサーバーを起動（Claude Code・Codexが使う） |
| `--setup [指定]` | Xのアカウント（設定名・既定のアカウント・Xユーザー名）を対話式で登録 |
| `--login [--account 名前]` | アカウント専用プロファイルのChromeを開き、Xに手でログインしてもらう（窓を閉じるまで待つ。macOSではCmd+QでChromeを終了するまで） |
| `--post-guard status` または `clear [--account 名前 \| --user 名前]` | 投稿の一時停止の確認と解除 |
| `--rejection-log on [--days N] \| off \| status \| show \| clear` | 伏字処理したXの拒否文面の期限付きローカル記録（既定は無効） |
| `--update-apply` | ダウンロード済みの更新を、他のPlumivoxが動いていないときだけ適用（ログオン時に実行） |
| `--uninstall-setup [--apply]` | Setup版の登録を解除（先に予定を確認し、`--apply`で実行） |
| `--version` | 版の表示 |
| `--help` | 利用者の言語で使い方を表示 |

`--setup`の指定:

| 指定 | 内容 |
| --- | --- |
| `--check` | 設定・プロファイルのフォルダー・Chromeの場所をローカルで確認。Chromeは起動せず、ネットワークにも接続しない |
| `--login` / `--no-login` | アカウントの追加直後にログインする／案内だけにする（既定は質問） |
| `--settings-path <パス>` | 使う設定ファイル（リンクを含まない絶対パス。Setupの導入先は拒否） |
| `--account <名前>` | 追加する設定名（既定は`main`） |
| `--default-account <名前>` | 追加時に記録する既定のアカウント |
| `--set-default-account <名前>` | 既定のアカウントだけを変更 |

終了コード: `--login`は、0（設定のユーザーでログインできた）、1（失敗または未ログイン）、2（引数の誤り）、3（別のアカウント、または照合できなかった）です。`--post-guard clear`は、端末で表示された名前（すべては`all`）を入力する必要があります。0が成功、1が保存先の異常または送信中、2が引数の誤り・端末でない・確認の不一致です。設定名がXユーザー名を含むものは`<user>`として保存されるため、`--user`で解除します。`plumivox --post-guard`・`--rejection-log`とMCPサーバーは`PLUMIVOX_STATE_DIR`を同じにしてください。表示言語は`PLUMIVOX_LANGUAGE`、次にOSに従います（9言語。MCPのツールの文言は英語のまま）。

Plumivoxには、管理プロキシの指定（`--proxy-daemon`・`--relay-log`・`--prepare-key`・`--private-key-path`・`--api-key`）はもうなく、不明な引数として拒否されます。
