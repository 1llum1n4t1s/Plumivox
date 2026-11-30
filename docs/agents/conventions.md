# ローカライズと README の規約

人が読む文言のローカライズと、README 多言語版の同期に関する規約。

- ローカライズ（[設計](../../DESIGN.md#ローカライズ)）: 人が読む文言（CLIの使い方・ヘルプ・エラー、`--setup`の質問と表示、Setup版の案内、`--uninstall-setup`の表示）は`src/locale.rs`の`tr`・`tr_with`で`src/locales/`の9言語の辞書から引く。人が読む文言を足す・変えるときは9言語の辞書を同時に更新し、`cargo test --locked --lib`の整合テスト（キー集合・プレースホルダー・参照キー）を通す。キーは文字列リテラルで渡す。AIが読む文言（`src/tool-definitions.json`のツール説明・入力スキーマ、MCP応答のエラー文）は英語のままにし、辞書を通さない。stdio MCPの経路から`tr`を呼ばない。
- READMEは英語の`README.md`が正本。`README.md`を変えたら、`README.ja.md`・`README.zh-CN.md`・`README.zh-TW.md`・`README.ko.md`・`README.es.md`・`README.fr.md`・`README.de.md`・`README.pt-BR.md`も同じ変更で直す（先頭の9言語の切替行、見出しとコードブロックの構成を揃える）。READMEの詳細は各READMEに埋め込み、別ファイルに分けない（`docs/readme/`は無い）。`docs/`の日本語文書からREADMEの詳細へのリンクは、`README.ja.md`の見出しのアンカー（例：`../README.ja.md#インストール`）を使う。
