# Setup の MCP 登録と Toolport 判定

Setup（Velopack）が Claude Code・Codex へ`plumivox`を登録する処理（`src/app_update/`・`src/toolport.rs`）の規約。概要は [setup-velopack.md](setup-velopack.md) を参照する。

## 登録

- `plumivox`登録（`--stdio`付き）は Plumivox のもの。公式CLI（`claude mcp add --scope user`・`codex mcp add`）で登録し、設定ファイルを直接書き換えない。登録前に`mcp get plumivox`で確かめ、この実行ファイルを指す登録は触らず、別の場所（旧プラグインの`dist`など）を指す同名の登録だけを remove → add で置き換える。利用者が無効にした登録（codex の`enabled = false`）は、自分を指していれば登録では触らず完了扱いにして解除では外し、別の場所を指していればどちらでも触らない。登録で無効のため変えなかった CLI は状態の`disabled`にも残し、案内は「済み」ではなく「無効な登録があるため変更していません」の行にする（完了扱いなので CLI は呼び直さない。利用者が有効に戻しても、状態を作り直すまで案内は変わらない）。codex は`mcp get plumivox --json`の`transport.command`を正規化して完全一致で比べる（`--json`を知らない古い codex は引数の誤りで終わるので、そのときだけ従来の形式で確かめる）。JSON を読めない・stdio なのに`command`が無い場合は、何も変えず失敗にする（codex の`add`は同名を上書きするため）。CLI は状態フォルダー（無ければホーム）を作業フォルダーにして呼び、claude の`Scope:`の行が`User config`以外（local・project の登録が隠している）なら、登録では`add --scope user`を試み、解除では外さず結果の行に残す。claude の`mcp get`の出力では、パスの前後が行頭・行末・空白・引用符（前側は`\\?\`も可）の出現だけを自分とみなす。状態ファイルと Run 値の導入先は実体を解決して比べ（解決できなければ Windows は大小・区切りを揃えた字面）、同じ実体の別の綴りを導入の移動とみなさない。`mcp get`の出力との照合には、実体を解決したパスと、状態ファイルの登録時のパス（同じ実体のときだけ）も使う。
- `mcp get`の非0終了は、出力が`No MCP server named "plumivox"`（claude）・`No MCP server named 'plumivox'`（codex）・`No MCP server found with name: plumivox`（古い claude）のときだけ「登録なし」とする。それ以外は、登録では`add`を試み、解除では失敗に数える。CLI の出力は診断ログや応答へ出さない。
- ログオン時の Run 値`<packId> Update`（`"<SystemRoot>\System32\conhost.exe" --headless "<exe>" --update-apply`）は、別の導入を指す値を上書き・削除しない。ただし、値が Plumivox の書く形で、指す実行ファイル・そのフォルダー・`Update.exe`（macOS は`.app`）がどれも無く、ボリュームはある場合は、実体の無い値として別の導入とみなさず、登録で置き換える（解除では消さない）。権限エラー・文字列以外の型・読めない値・リンクは残す。
- アンインストールと`--uninstall-setup --apply`は自分を指す登録だけを外し、データフォルダーは残す。`off`でも解除は行う。`--uninstall-setup --apply`は CLI 1回30秒で、解除に失敗が残れば（CLI が無い・登録が無い・別の登録を残した場合は含めない）`status: incomplete`・終了コード1。アンインストールフックは3秒・終了コード0のまま。解除に失敗が残る間は、状態ファイルを消さず`unregistering`を立て、MCP の起動と`--update-apply`は登録も Run 値も作り直さない。この印は、導入・更新フック、引数なしの起動、解除の成功で消える。印は付けた実行ファイルと同じ実体にだけ効き、同じ packId の別の導入は印を無視して状態を作り直す。解除は最初に`setup-registration.lock`を上限付きで待って取り（フックは3秒、`--uninstall-setup --apply`は30秒）、印・Run 値・CLI・状態の削除の間持つ。取れなければ解除は試みたうえで失敗に数える。印を知らない旧版は読み飛ばす。
- 旧プラグイン（`plumivox@<マーケットプレイス>`）が有効なままかは`src/app_update/legacy.rs`が両 CLI の設定を読み取りだけで検知して警告する（診断ログ・起動時の案内・状態ファイルの`legacyPlugins`）。設定は自動で書き換えない。

## Toolport 判定

- Toolport の設定は書き換えない。クライアントごとに、ゲートウェイがあり（実行ファイルが実在し）、registry に`command`のファイル名（大文字小文字を区別せず、`.exe`があれば除く）が`plumivox`で`--stdio`を付けて起動する有効なサーバーがあり、ゲートウェイのプロファイルで有効なら、`src/toolport.rs`が読み取りだけで「提供中」と判定し、直接登録を省いて状態の`skipped`に理由を残す。提供中は、そのサーバーの`command`が自分と同じ実体（リンク・大小・短縮名をたどって比べ、解決できなければ字面で比べる）なら`toolport`、別の実行ファイルなら`toolport-foreign`（`ServedElsewhere`）とし、後者は`app-update.log`へ警告（Toolport 側の command は書かない）と初回の案内（`welcome.toolport_foreign`）で向け直しを促す。判定できなければ直接登録する。判定は Windows・macOS・Linux で行い（OS に依存せず、上のファイル名の規則で一致させる）、その他の OS は判定せず直接登録する。quarantine は判定しない。
- `app-update.json`の`mcp_registration`: `auto`（既定）・`direct`・`off`。不正値は`auto`扱い。判定結果の種類・`Unknown`の理由・不正値は登録処理の前に1回`app-update.log`へ残す（秘密値は入れない）。
- 既存の直接登録は外さない。一度直接登録したクライアントは外されても足し直さず、戻すのは省いたクライアントと前回未完了のクライアントだけ。省いた後にゲートウェイが消えた（サーバーが一致しても実行ファイルが無い場合を含む）ら、次の`ensure_registered`（引数なしの起動・stdio MCP・ログオン時の`--update-apply`）で直接登録し、Toolport側で無効化・削除した場合は足さない。
- 理由が`toolport`・`toolport-foreign`で`auto`のときは、CLI の有無に関係なく起動のたびに判定し直す（`mcp_registration`が`direct`なら直接登録、`off`なら何もしない）。`Served`↔`ServedElsewhere`で理由だけを書き換え（`foreign`へ変えた回は警告、`toolport`へ戻した回は通常の省略をログに残す）、同じ理由のままなら何も記録しない。`foreign`で`NotConnected`になれば CLI があるときだけ直接登録して`done`へ移し、`NotServed`・`Unknown`は何もしない。知らない理由は読み捨てるので、旧版へ戻しても状態ファイルは読める。
- 状態の作り直し時に提供中なら CLI を呼ばないため、移動前の exe を指す直接登録は残る。
- Codexで直接登録を省くと旧プラグインのMCPをユーザー登録で抑える効果が無くなり、二重起動し得る（`legacy.rs`の警告は出る）。
- `src/toolport.rs`は Edictora`crates/edictora/src/install/toolport.rs`が正本のバイト同一の複製（Remnifold`native/src/toolport.rs`も同じ）。ここでは編集せず、正本で変えて3つへ配り直す。
