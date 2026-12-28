---
name: run-plumivox
description: Plumivox（X 用の MCP サーバー）をビルド・起動・実行し、X に接続しない動作確認やテストを行う。
---

`driver.mjs` が debug 版の `plumivox --stdio` を隔離した設定・状態で起動し、`initialize`・`tools/list`・`list_accounts` を
設定なしと架空アカウントありで呼ぶ。Chrome を開かず、X に接続しない。画面は無い。前提は Windows、Rust、Bun。

## 起動して操作（まずこれ）

```powershell
cargo build --locked
bun --no-env-file .claude/skills/run-plumivox/driver.mjs
```

最後に `OK` が出れば成功。設定なしは `CONFIG_UNAVAILABLE`、架空アカウントは `browserProfile: missing` で出る。
driver は `PLUMIVOX_SECRETS_FILE`・`PLUMIVOX_STATE_DIR`・ホームを一時フォルダーへ向け、終わると消す。

## テスト

```powershell
cargo test --locked --lib config::tests
```

偽 Chrome を使う E2E（`cargo xtask test-e2e`）と全件は `AGENTS.md` の「必須コマンド」。

## 落とし穴

- `login_account`・`check_session`・投稿や読み取りのツール、`--setup`・`--login` は Chrome と X に触れる。確認目的では呼ばない。
- 隔離の 2 変数を省くと本人の設定とアカウントのプロファイルを使う。
