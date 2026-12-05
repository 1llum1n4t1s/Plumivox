# Setup（Velopack）の隔離検証

[testing.md](../agents/testing.md) から分けた、`cargo xtask test-setup-velopack-e2e`が本物の導入に触れずに検証する方法。

検証は本物の導入に触れずに行う: テスト用 packId`PlumivoxVelopackTest`（`PlumivoxApp`を使わない）、`--installto`は外部の作業フォルダー配下、子プロセスの`LOCALAPPDATA`・`APPDATA`・`USERPROFILE`・`HOME`・`CODEX_HOME`・`CLAUDE_CONFIG_DIR`・`TEMP`/`TMP`・`PLUMIVOX_SECRETS_FILE`をその配下へ、`PATH`はスタブ（`tests/cli-stub.rs`の`plumivox-cli-stub`）と System32 だけにする。`cargo xtask test-setup-velopack-e2e`がこれを行い、テスト用の Run 値・Uninstall の項目・導入先を本物のアンインストーラーで外して、本番の値と本物の`plumivox`登録の不変を確かめる。長く動く子プロセスは導入先の`plumivox.exe --stdio`を使う。Run キーの単体テストは非公開の app hive（`RegLoadAppKeyW`）で行い、本物の Run キーを使わない。本物の Setup・`~/.claude`・`~/.codex`・Toolport の登録・HKCU Run には触れない。
