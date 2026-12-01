//! Instrumentation for isolated E2E fixtures, compiled only with the test-fixture feature.
use serde_json::{Value, json};
use std::{
    fs,
    path::Path,
    sync::{
        OnceLock,
        atomic::{AtomicU64, Ordering},
    },
};

static CONFIG: OnceLock<Value> = OnceLock::new();
static CONFIG_READS: AtomicU64 = AtomicU64::new(0);

fn config() -> &'static Value {
    CONFIG.get_or_init(|| {
        std::env::var_os("PLUMIVOX_TEST_HOOKS")
            .and_then(|file| fs::read(file).ok())
            .and_then(|bytes| serde_json::from_slice(&bytes).ok())
            .unwrap_or(Value::Null)
    })
}

/// 環境変数をミリ秒として読む（未設定・数でないときは `None`）。試験用の待ち時間の上書きに使う。
pub fn env_ms(name: &str) -> Option<std::time::Duration> {
    std::env::var(name)
        .ok()
        .and_then(|v| v.parse::<u64>().ok())
        .map(std::time::Duration::from_millis)
}

fn file(name: &str) -> Option<&'static Path> {
    config().get(name)?.as_str().map(Path::new)
}

/// MCP の応答を返す直前に呼ぶ。規格上取り消された応答は抑制されるため、安全な error code だけを別途観測する。
pub fn end_call(name: &str, result: &Value) {
    if ![
        "post_tweet",
        "get_my_posts",
        "get_tweets",
        "get_following_feed",
        "search_tweets",
    ]
    .contains(&name)
    {
        return;
    }
    let content: Value = result
        .pointer("/content/0/text")
        .and_then(Value::as_str)
        .and_then(|text| serde_json::from_str(text).ok())
        .unwrap_or(Value::Null);
    let code = result
        .pointer("/error/code")
        .or_else(|| result.pointer("/structuredContent/error/code"))
        .or_else(|| content.pointer("/error/code"));
    if let (Some(path), Some(code)) = (file("result_path"), code.and_then(Value::as_str)) {
        let _ = fs::write(path, json!({"code": code}).to_string());
    }
}

/// 設定を読んだ直後に呼ぶ。最初の1回の後で既定のアカウントを書き換え、読み直しの扱いを試験する。
/// `value` は読む欄だけを持つ値で、秘密は含まない（試験の設定はユーザー名だけを持つ）。
pub fn config_read(path: &Path, value: &Value) {
    if CONFIG_READS.fetch_add(1, Ordering::SeqCst) != 0 {
        return;
    }
    if let Some(account) = config()
        .get("mutate_default_after_first_read")
        .and_then(Value::as_str)
    {
        let mut changed = value.clone();
        // 実際に読まれる節（`x_accounts` があればそれ、無ければ旧 `twitterapi_io`）の既定を書き換える。
        let section = if value["x_accounts"].is_object() {
            "x_accounts"
        } else {
            "twitterapi_io"
        };
        changed[section]["default_account"] = json!(account);
        let _ = fs::write(path, changed.to_string());
    }
}
