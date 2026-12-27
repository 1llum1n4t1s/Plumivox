use crate::{
    browser::{
        cancel::CancelSignal,
        host::{BrowserHost, Purpose},
        page::CdpPage,
    },
    config::{self, AccountStore, XAccount},
    error::{AppError, Result},
    login_cli::LOGIN_URL,
    post_guard, rejection_log,
    x::{
        account_check::{self, SETTLE_WAIT, SessionState},
        compose,
        interactive::{
            self, ActionKind, ActionRequest, Closing, NewSession, PostBinding, SessionStore,
        },
        outcome,
        post::{self, PostDeadline, PostRequest, PostRun, RejectionSink},
        read, urls,
    },
};
use serde_json::{Value, json};
use std::{
    collections::HashMap,
    path::{Path, PathBuf},
    sync::{Arc, OnceLock},
    time::Duration,
};
use tokio::{
    io::{AsyncBufReadExt, AsyncWriteExt, BufReader},
    sync::Mutex,
    task::JoinSet,
};
use tokio_util::sync::CancellationToken;

#[derive(Default)]
pub struct Options {
    pub secrets_path: Option<PathBuf>,
    pub state_directory: Option<PathBuf>,
    pub profile: Option<String>,
}

fn tool_definitions() -> &'static Value {
    static TOOLS: OnceLock<Value> = OnceLock::new();
    TOOLS.get_or_init(|| {
        serde_json::from_str(include_str!("tool-definitions.json")).expect("bundled MCP schemas")
    })
}

/// Zodと同じ入力境界。未知のプロパティは実処理に渡さず、秘密入力をエラーに転載しない。
fn validate(input: &Value, schema: &Value) -> std::result::Result<Value, ()> {
    validate_with_patterns(input, schema, &mut HashMap::new())
}

fn validate_with_patterns<'schema>(
    input: &Value,
    schema: &'schema Value,
    patterns: &mut HashMap<&'schema str, regex::Regex>,
) -> std::result::Result<Value, ()> {
    if let Some(values) = schema["enum"].as_array()
        && !values.contains(input)
    {
        return Err(());
    }
    match schema["type"].as_str() {
        Some("object") => {
            let object = input.as_object().ok_or(())?;
            let mut result = json!({});
            if let Some(properties) = schema["properties"].as_object() {
                for (key, child) in properties {
                    if let Some(value) = object.get(key) {
                        result[key] = validate_with_patterns(value, child, patterns)?;
                    } else if let Some(value) = child.get("default") {
                        result[key] = value.clone();
                    } else if schema["required"]
                        .as_array()
                        .is_some_and(|items| items.iter().any(|item| item.as_str() == Some(key)))
                    {
                        return Err(());
                    }
                }
            }
            Ok(result)
        }
        Some("string") => {
            let text = input.as_str().ok_or(())?;
            let length = text.encode_utf16().count() as u64;
            if let Some(pattern) = schema["pattern"].as_str() {
                let compiled = match patterns.entry(pattern) {
                    std::collections::hash_map::Entry::Occupied(entry) => entry.into_mut(),
                    std::collections::hash_map::Entry::Vacant(entry) => entry.insert(
                        regex::RegexBuilder::new(pattern)
                            .unicode(false)
                            .build()
                            .map_err(|_| ())?,
                    ),
                };
                if !compiled.is_match(text) {
                    return Err(());
                }
            }
            if schema["minLength"].as_u64().is_some_and(|min| length < min)
                || schema["maxLength"].as_u64().is_some_and(|max| length > max)
            {
                return Err(());
            }
            Ok(input.clone())
        }
        Some("boolean") if input.is_boolean() => Ok(input.clone()),
        Some("integer") | Some("number") => {
            let number = input.as_f64().ok_or(())?;
            if !number.is_finite()
                || (schema["type"] == "integer" && number.fract() != 0.0)
                || schema["minimum"].as_f64().is_some_and(|min| number < min)
                || schema["maximum"].as_f64().is_some_and(|max| number > max)
            {
                return Err(());
            }
            // `20.0` のような整数は整数にして渡す（後段の `as_u64` は小数の形を受け付けない）
            if schema["type"] == "integer" && input.is_f64() {
                return Ok(json!(number as i64));
            }
            Ok(input.clone())
        }
        Some("array") => {
            let values = input.as_array().ok_or(())?;
            if schema["minItems"]
                .as_u64()
                .is_some_and(|min| (values.len() as u64) < min)
                || schema["maxItems"]
                    .as_u64()
                    .is_some_and(|max| values.len() as u64 > max)
            {
                return Err(());
            }
            Ok(Value::Array(
                values
                    .iter()
                    .map(|value| validate_with_patterns(value, &schema["items"], patterns))
                    .collect::<std::result::Result<Vec<_>, _>>()?,
            ))
        }
        _ => Err(()),
    }
}

struct Server {
    accounts: AccountStore,
    /// 投稿・ログイン状態の確認が使う Chrome（状態ルートは `accounts` と同じ解決）。
    browser: BrowserHost,
    /// 固定手順が想定外の画面で止まって残したタブ（このプロセスのメモリだけ）
    sessions: SessionStore,
    /// 止まった投稿のタブの、止まった時点のパス（`(browserSession, パス)`。新しい順に最大 16 件）。
    /// 再開の `post_tweet` が今のパスと照合する。セッションの表（`interactive`）は別の担当のため、横に持つ
    stop_paths: std::sync::Mutex<Vec<(String, String)>>,
}

/// `stop_paths` に持つ件数の上限
const MAX_STOP_PATHS: usize = 16;

/// 投稿の失敗に、送信前のどの段階で止まったか（`stage`）を足す。付けない失敗は `pre_send` になる
fn at_stage(mut error: AppError, stage: &str) -> AppError {
    if !error.details.is_object() {
        error.details = json!({});
    }
    error.details["stage"] = json!(stage);
    error
}

impl Server {
    fn remember_stop_path(&self, session: &str, path: Option<String>) {
        let (Some(path), Ok(mut paths)) = (path, self.stop_paths.lock()) else {
            return;
        };
        paths.retain(|(id, _)| id != session);
        paths.insert(0, (session.to_owned(), path));
        paths.truncate(MAX_STOP_PATHS);
    }

    fn stop_path(&self, session: &str) -> Option<String> {
        let paths = self.stop_paths.lock().ok()?;
        paths
            .iter()
            .find(|(id, _)| id == session)
            .map(|(_, path)| path.clone())
    }
}

impl Server {
    /// 投稿する（ブラウザ経路）。順序: アカウント選択 → 本文・画像の検証 → 冷却ガードの取得 →
    /// Chrome で投稿（クリックは1回） → 結果に応じて記録（`finish`）か記録なしの解放（`release`）。
    /// 冷却中は Chrome を起動しない（`acquire` が先）。投稿・画像の送信を自動で再試行しない。
    /// 拒否文面の記録（`rejection_log`）は、利用者が CLI で期限付きに有効にしているときだけ、ブラウザが受け取った
    /// X の応答（CreateTweet・upload）の `errors[].message` を伏字にして保存する（[`save_rejections`]）。
    async fn post_tweet(
        &self,
        selected: &XAccount,
        input: &Value,
        cancel: CancellationToken,
        deadline: PostDeadline,
    ) -> Result<Value> {
        let post = {
            let input = input.clone();
            tokio::task::spawn_blocking(move || compose::validate(&input))
                .await
                .map_err(|_| internal_error())?
                .map_err(|error| at_stage(error, "input_validation"))?
        };
        let uploads = post.media.len();
        let kind = post.kind;
        let resume = match (
            input["browserSession"].as_str(),
            input["submitRef"].as_u64(),
        ) {
            (None, None) => None,
            (Some(id), Some(reference)) => {
                Some((id.to_owned(), u32::try_from(reference).unwrap_or(u32::MAX)))
            }
            _ => {
                return Err(at_stage(
                    AppError::new(
                        "BROWSER_ACTION_INVALID",
                        "browserSession and submitRef must be given together to continue a stopped post.",
                    ),
                    "input_validation",
                ));
            }
        };
        // 続きの投稿は、先にセッションを借りて照合する（設定が書き換わって別のアカウントになっていたら、
        // 古いタブを閉じて拒否する。新しいユーザー名のプロファイルが無くても、古いタブは残さない）。
        let claimed = match &resume {
            Some((id, _)) => Some(
                self.claim_session(id, selected, Some("post_tweet"))
                    .await
                    .map_err(|error| at_stage(error, "browser_prepare"))?,
            ),
            None => None,
        };
        // プロファイルが無い（まだ `--login` していない）なら、Chrome も冷却の記録も作らずに止める。
        if !self.browser.profile_exists(&selected.user_name) {
            if let Some(claimed) = &claimed {
                self.sessions.release_busy(&claimed.id);
            }
            let mut error = account_check::session_required();
            error.details["stage"] = json!("browser_prepare");
            error.details["postAttempted"] = json!(false);
            error.details["uploadAttempts"] = json!(0);
            return Err(error);
        }
        // 続きの投稿は、止まったときの本文・画像と同じものだけ（別の内容を同じタブへ送らない）。
        let claimed = match claimed {
            Some(claimed) => {
                if claimed.binding.as_ref() != Some(&PostBinding::of(&post)) {
                    self.sessions.release_busy(&claimed.id);
                    return Err(at_stage(
                        interactive::session_mismatch(),
                        "input_validation",
                    ));
                }
                Some(claimed)
            }
            None => None,
        };
        // 止まった時点のパスが分からないセッションは、再開の条件を確かめられないので使わない。
        let stopped_path = match &claimed {
            Some(claimed) => match self.stop_path(&claimed.id) {
                Some(path) => Some(path),
                None => {
                    self.discard_session(claimed).await;
                    return Err(at_stage(interactive::session_invalid(), "browser_prepare"));
                }
            },
            None => None,
        };
        let binding = PostBinding::of(&post);
        // 状態ファイルにはユーザー名を残さない（設定名がユーザー名を含むだけでも `<user>` にする）。
        let label = recorded_account(
            &selected.account,
            Some(&selected.user_name),
            std::slice::from_ref(&selected.user_name),
        );
        // 冷却中・別の投稿が送信中なら、ここで断る（Chrome も起動しない）。
        let guard = match post_guard::acquire(
            self.accounts.state_root(),
            &selected.user_name,
            &label,
        )
        .await
        {
            Ok(guard) => guard,
            Err(error) => {
                if let Some(claimed) = &claimed {
                    self.sessions.release_busy(&claimed.id);
                }
                return Err(error);
            }
        };
        // 利用者が CLI で期限付きに有効にしているときだけ、X の拒否文面を伏字にして集める。
        let rejection_root = self
            .accounts
            .state_root()
            .filter(|root| rejection_log::is_enabled(root))
            .map(Path::to_path_buf);
        let sink = rejection_root
            .as_ref()
            .map(|_| RejectionSink::new(vec![selected.user_name.clone()], post.text.clone()));
        let weighted = post.weighted;
        let host = self.browser.clone();
        let user_name = selected.user_name.clone();
        let signal = CancelSignal::new(cancel);
        let task_sink = sink.clone();
        let plan = claimed
            .clone()
            .zip(resume.as_ref().map(|(_, r)| *r))
            .zip(stopped_path);
        let joined = tokio::task::spawn_blocking(move || -> Result<Option<PostRun>> {
            let profile = host.profile_dir(&user_name)?;
            // 排他（冷却ガード）を取った後なので、残っている添付の複製は前の強制終了の残り
            post::remove_stale_uploads(&profile);
            let staging_root = profile.join("uploads");
            let request = PostRequest {
                deadline,
                rejection: task_sink.as_ref(),
                user_name: &user_name,
                post: &post,
                staging_root: &staging_root,
            };
            Ok(match &plan {
                Some(((claimed, submit_ref), stopped_path)) => {
                    post::resume(&host, &request, claimed, *submit_ref, stopped_path, &signal)
                }
                None => Some(post::publish(&host, &request, &signal)),
            })
        })
        .await;
        let run = match joined {
            Ok(Ok(Some(run))) => run,
            // 残したタブが無くなっていた（何も送っていない）。記録に残った古いタブも閉じる（無ければ記録だけが消える）。
            Ok(Ok(None)) => {
                if let Some(claimed) = &claimed {
                    self.discard_session(claimed).await;
                }
                post_guard::release(guard).await;
                return Err(at_stage(interactive::session_invalid(), "browser_prepare"));
            }
            // プロファイルの場所を用意できなかった（何も送っていない）。
            Ok(Err(error)) => {
                if let Some(claimed) = &claimed {
                    self.sessions.release_busy(&claimed.id);
                }
                post_guard::release(guard).await;
                return Err(at_stage(error, "browser_prepare"));
            }
            // 手順が異常終了した。クリックの有無が分からないので、成否不明として記録する。
            // 借りていた残りタブは、使えなくなったので閉じる（外すだけでは Chrome に残る）。
            Err(_) => {
                if let Some(claimed) = &claimed {
                    self.discard_session(claimed).await;
                }
                return post_guard::finish(guard, Err(outcome::uncertain(uploads))).await;
            }
        };
        let PostRun {
            mut result,
            record,
            kept,
            kept_path,
            tab_closed,
        } = run;
        // 止まったタブの扱い: 続きでまた止まったら同じセッションを更新し、そうでなければ終える。
        match (&claimed, kept) {
            (Some(claimed), Some(kept)) => {
                self.sessions
                    .put_back(&claimed.id, Some(kept.refs.clone()), false);
                self.remember_stop_path(&claimed.id, kept_path);
                if let Err(error) = &mut result {
                    interactive::annotate_kept(
                        error,
                        &claimed.id,
                        kept.submit_ref,
                        "post_tweet",
                        self.stop_path(&claimed.id).as_deref(),
                    );
                }
            }
            (Some(claimed), None) => {
                // タブに触る前の失敗（別のプロセスが使用中・画面あり）は、セッションを残して後でやり直せる。
                // それ以外は、残していたタブも閉じて終える（外すだけでは Chrome に残る）。
                let retryable = matches!(
                    &result,
                    Err(error) if matches!(
                        error.code.as_str(),
                        "BROWSER_BUSY" | "BROWSER_PROFILE_IN_USE"
                    )
                );
                if tab_closed {
                    // タブはもう無い。プロファイルのロックを待って閉じ直さない
                    self.sessions.remove(&claimed.id);
                } else if retryable {
                    self.sessions.release_busy(&claimed.id);
                } else {
                    self.discard_session(claimed).await;
                }
            }
            (None, Some(kept)) => {
                let submit_ref = kept.submit_ref;
                let (id, closing) = self.sessions.register(NewSession {
                    account: selected.account.clone(),
                    user_name: selected.user_name.clone(),
                    tool: "post_tweet".to_owned(),
                    kept,
                    binding: Some(binding),
                });
                self.remember_stop_path(&id, kept_path);
                self.close_tabs(closing).await;
                if let Err(error) = &mut result {
                    let path = self.stop_path(&id);
                    interactive::annotate_kept(
                        error,
                        &id,
                        submit_ref,
                        "post_tweet",
                        path.as_deref(),
                    );
                }
            }
            (None, None) => {}
        }
        // 拒否の文面の記録は、投稿・再試行・応答の流れに影響させない（失敗・時間切れは無視する）。
        if let (Some(sink), Some(root)) = (&sink, rejection_root) {
            let target = RejectionTarget { label: &label };
            save_rejections(
                root,
                target,
                sink.take(),
                &mut result,
                weighted,
                (kind, uploads),
            )
            .await;
        }
        if record {
            post_guard::finish(guard, result).await
        } else {
            post_guard::release(guard).await;
            result
        }
    }

    /// 読み取り4ツール（ブラウザ経路）。順序: アカウント選択 → 引数の検証 → プロファイルの有無の確認 →
    /// Chrome で読む（`x::read`）。プロファイルが無ければ Chrome を起動せず `SESSION_REQUIRED` で止める。
    /// 読み取りはプロキシ・外部 API・保存済みセッションを使わず、投稿ボタンを押さず、冷却ガードにも触れない。
    /// 取り消しは `CancelSignal` で Chrome の操作へ渡す。
    async fn read_tool(
        &self,
        tool: &str,
        selected: &XAccount,
        input: &Value,
        cancel: CancellationToken,
    ) -> Result<Value> {
        let selected = selected.clone();
        let job = ReadJob::from_input(tool, input)?;
        // 止まった読み取りの続き: 古いタブを閉じて、最初から読み直す（途中の画面を引き継がない）。
        // プロファイルの確認より先に行う（別のユーザー名へ書き換わっていたら、古いタブを残さない）。
        if let Some(id) = input["browserSession"].as_str() {
            let claimed = self.claim_session(id, &selected, Some(tool)).await?;
            self.discard_session(&claimed).await;
        }
        if !self.browser.profile_exists(&selected.user_name) {
            return Err(account_check::session_required());
        }
        let host = self.browser.clone();
        let signal = CancelSignal::new(cancel);
        let (account, user_name) = (selected.account.clone(), selected.user_name.clone());
        let joined = tokio::task::spawn_blocking(move || {
            let verify = |page: &CdpPage, cancel: &CancelSignal| -> Result<()> {
                page.navigate(&urls::home_url(), cancel)?;
                account_check::ensure_signed_in(page, &selected.user_name, SETTLE_WAIT, cancel)?;
                Ok(())
            };
            let kept = std::sync::Mutex::new(None);
            let ctx = read::ReadContext {
                host: &host,
                cancel: &signal,
                account: &selected.account,
                user_name: &selected.user_name,
                verify_account: Some(&verify),
                kept: &kept,
            };
            let result = job.run(&ctx);
            let kept = kept.lock().ok().and_then(|mut slot| slot.take());
            (result, kept)
        })
        .await
        .map_err(|_| internal_error())?;
        let (mut result, kept) = joined;
        if let (Some(kept), Err(error)) = (kept, &mut result) {
            let (id, closing) = self.sessions.register(NewSession {
                account,
                user_name,
                tool: tool.to_owned(),
                kept,
                binding: None,
            });
            self.close_tabs(closing).await;
            interactive::annotate_kept(error, &id, None, tool, None);
        }
        result
    }

    /// セッションを借りる。借りたセッションに保存したユーザー名が、今の設定のユーザー名と違えば
    /// （止まった後に設定が書き換わった）、別のアカウントのタブなので使わず、閉じて `BROWSER_SESSION_INVALID`。
    /// 以降の冷却の確認・操作は、保存したユーザー名（`Claimed::user_name`）で行う。
    async fn claim_session(
        &self,
        id: &str,
        selected: &XAccount,
        tool: Option<&str>,
    ) -> Result<interactive::Claimed> {
        let claimed = self
            .sessions
            .claim(id, &selected.account, tool, interactive::idle_ttl())?;
        if config::user_key(&claimed.user_name) == config::user_key(&selected.user_name) {
            return Ok(claimed);
        }
        self.discard_session(&claimed).await;
        Err(interactive::session_invalid())
    }

    /// 借りたセッションを記録から外し、残したタブも閉じる（外すだけでは Chrome に残る）
    async fn discard_session(&self, claimed: &interactive::Claimed) {
        self.sessions.remove(&claimed.id);
        self.close_tabs(vec![Closing {
            user_name: claimed.user_name.clone(),
            target_id: claimed.target_id.clone(),
        }])
        .await;
    }

    /// 閉じるタブを（プロファイルごとにまとめて）閉じる。失敗は無視する（次の掃除・Chrome の終了で片付く）
    async fn close_tabs(&self, closing: Vec<Closing>) {
        if closing.is_empty() {
            return;
        }
        let host = self.browser.clone();
        let _ = tokio::task::spawn_blocking(move || {
            let signal = CancelSignal::never();
            let mut groups: Vec<(String, Vec<String>)> = Vec::new();
            for item in closing {
                match groups.iter_mut().find(|(user, _)| *user == item.user_name) {
                    Some((_, targets)) => targets.push(item.target_id),
                    None => groups.push((item.user_name, vec![item.target_id])),
                }
            }
            for (user, targets) in groups {
                let _ = host.close_kept_tabs(&user, &targets, &signal);
            }
        })
        .await;
    }

    /// 無操作の期限を過ぎた残りタブを閉じる
    async fn sweep(&self) {
        self.close_tabs(self.sessions.take_expired(interactive::idle_ttl()))
            .await;
    }

    /// `browser_snapshot` と `browser_action`（残したタブへつなぎ直す。投稿ボタンは押せない）。
    /// 順序: アカウント選択 → 入力の検査 → セッションを借りる（保存したユーザー名が今の設定と違えば閉じて拒否） →
    /// 冷却ガードの確認（保存したユーザー名で。冷却中は Chrome に触れない） →
    /// Chrome で実行 → 画面が変わったらセッションを更新・終了。
    async fn browser_step(
        &self,
        tool: &str,
        selected: &XAccount,
        input: &Value,
        cancel: CancellationToken,
    ) -> Result<Value> {
        let request = if tool == "browser_action" {
            Some(ActionRequest::from_input(input)?)
        } else {
            None
        };
        let id = input["browserSession"].as_str().unwrap_or_default();
        let closing_only = request
            .as_ref()
            .is_some_and(|r| r.kind == ActionKind::Close);
        // 設計 §4「冷却中は Chrome に触れない」の例外: `close` はタブを閉じるだけで X へ何も送らないので、
        // 冷却中でも許す（定期の片付け `sweep` も同じ）。それ以外は冷却中なら断る。
        // 冷却の確認は、セッションに保存したユーザー名で行う（設定が書き換わって別のアカウントになっていたら、
        // `claim_session` が閉じて拒否する）ので、先にセッションを借りる。
        let claimed = self.claim_session(id, selected, None).await?;
        if !closing_only
            && let Err(error) =
                post_guard::check_open(self.accounts.state_root(), &claimed.user_name).await
        {
            self.sessions.release_busy(&claimed.id);
            return Err(error);
        }
        if closing_only {
            self.discard_session(&claimed).await;
            return Ok(json!({"closed": true}));
        }
        if request.is_some() && claimed.actions >= interactive::MAX_ACTIONS {
            self.discard_session(&claimed).await;
            return Err(AppError::new(
                "BROWSER_SESSION_LIMIT",
                "This browser session reached its action limit and was closed.",
            ));
        }
        let host = self.browser.clone();
        let signal = CancelSignal::new(cancel);
        let worker = claimed.clone();
        let joined = tokio::task::spawn_blocking(move || match &request {
            Some(request) => interactive::run_action(
                &host,
                &worker.user_name,
                &worker.target_id,
                request,
                &worker.refs,
                &signal,
            ),
            None => interactive::run_snapshot(&host, &worker.user_name, &worker.target_id, &signal),
        })
        .await;
        let counted = tool == "browser_action";
        match joined {
            Ok(Ok(Some(op))) => {
                if op.keep {
                    self.sessions.put_back(&claimed.id, op.refs, counted);
                } else {
                    self.sessions.remove(&claimed.id);
                }
                let mut value = op.result?;
                value["browserSession"] = json!(claimed.id);
                Ok(value)
            }
            // タブが無くなっていた（閉じられた・期限切れ・別プロセスが片付けた）。
            Ok(Ok(None)) => {
                self.discard_session(&claimed).await;
                Err(interactive::session_invalid())
            }
            Ok(Err(error)) => {
                let error = AppError::from(error);
                // 別のプロセスが使用中・画面あり: セッションは残して後でやり直せる。それ以外は終える。
                if matches!(
                    error.code.as_str(),
                    "BROWSER_BUSY" | "BROWSER_PROFILE_IN_USE"
                ) {
                    self.sessions.release_busy(&claimed.id);
                } else {
                    self.discard_session(&claimed).await;
                }
                Err(error)
            }
            // 手順が異常終了した。セッションを外すだけでなく、残したタブも閉じる。
            Err(_) => {
                self.discard_session(&claimed).await;
                Err(internal_error())
            }
        }
    }

    /// ログイン状態を確かめる（読み取り専用）。画面なしで開き、投稿・ログイン操作はしない。
    /// 未ログインは失敗にせず `signedIn: false` で返す。
    async fn check_session(&self, selected: &XAccount, cancel: CancellationToken) -> Result<Value> {
        // プロファイルが無ければ、Chrome を起動せず（プロファイルも作らず）未ログインとして返す。
        let (signed_in, matches) = if self.browser.profile_exists(&selected.user_name) {
            let host = self.browser.clone();
            let user_name = selected.user_name.clone();
            let signal = CancelSignal::new(cancel);
            let observed = tokio::task::spawn_blocking(move || {
                host.with_page(&user_name, Purpose::Read, &signal, |page| {
                    page.enable(&signal)?;
                    page.navigate(&urls::home_url(), &signal)?;
                    Ok(account_check::observe_session(
                        page,
                        &user_name,
                        SETTLE_WAIT,
                        &signal,
                    ))
                })
            })
            .await
            .map_err(|_| internal_error())??;
            let (state, _) = observed?;
            match state {
                SessionState::Ready => (true, true),
                SessionState::Mismatch => (true, false),
                _ => (false, false),
            }
        } else {
            (false, false)
        };
        let mut result = json!({
            "account": selected.account,
            "userName": selected.user_name,
            "signedIn": signed_in,
            "userMatches": matches,
        });
        if !matches {
            result["nextStep"] = json!(account_check::login_next_step(
                Some(&selected.account),
                signed_in
            ));
        }
        Ok(result)
    }

    /// 専用プロファイルの Chrome を、X のログイン画面で画面ありで開く（利用者が手でサインインするため）。
    /// ポートも CDP も付けない普通の Chrome で、開いたら窓が閉じるのは待たずに返す（本人確認は、利用者が窓を閉じた後に
    /// `check_session` で行う）。X の資格情報は扱わず、入力を代行しない。自動で再試行せず、冷却ガードには触れない。
    /// 標準出力へは何も書かない（`login_cli` の案内は使わない）。
    async fn login_account(&self, selected: &XAccount, cancel: CancellationToken) -> Result<Value> {
        let host = self.browser.clone();
        let user_name = selected.user_name.clone();
        let signal = CancelSignal::new(cancel);
        tokio::task::spawn_blocking(move || {
            host.open_login_window_in_background(&user_name, LOGIN_URL, &signal)
        })
        .await
        .map_err(|_| internal_error())??;
        Ok(json!({
            "windowOpened": true,
            "nextStep": account_check::login_window_opened_next_step(&selected.user_name),
        }))
    }

    /// アカウント一覧。設定名・既定・ユーザー名・`browserProfile`（専用プロファイルの有無）・
    /// `postConfigured`（ユーザー名が正しい形式で、プロファイルがある）を返す。
    /// 設定の読み取りは `x_accounts`（と旧設定のユーザー名・既定）の 1 回だけ。
    async fn list_accounts(&self) -> Result<Value> {
        let listed = self.accounts.list_x_accounts().await?;
        let duplicates = listed.duplicates;
        let accounts = listed
            .accounts
            .into_iter()
            .map(|info| {
                let mut entry = json!({});
                let profile = info
                    .user_name
                    .as_deref()
                    .is_some_and(|name| self.browser.profile_exists(name));
                entry["account"] = json!(info.account);
                entry["isDefault"] = json!(info.is_default);
                entry["userName"] = json!(info.user_name);
                entry["browserProfile"] = json!(if profile { "present" } else { "missing" });
                entry["postConfigured"] = json!(profile);
                entry
            })
            .collect::<Vec<_>>();
        let mut result = json!({"accounts": accounts});
        // 重複は一覧では拒否せず、警告として示す（実行時のアカウント選択は `ACCOUNT_DUPLICATE` で拒否する）。
        if !duplicates.is_empty() {
            result["warnings"] = json!([{
                "code": "ACCOUNT_DUPLICATE",
                "message": "Two or more account settings share an X user name, or their names differ only in letter case. Every tool that uses an account is refused until the settings are fixed.",
                "duplicates": duplicates.to_value(),
            }]);
        }
        Ok(result)
    }

    async fn call(&self, name: &str, input: &Value, cancel: CancellationToken) -> Result<Value> {
        let account = input["account"].as_str();
        // 投稿の期限は、掃除やロックの待ちより前の呼び出し開始から数える
        let deadline = PostDeadline::start(std::time::Instant::now());
        self.sweep().await;
        match name {
            "browser_snapshot" | "browser_action" | "post_tweet" | "check_session"
            | "login_account" | "get_my_posts" | "get_tweets" | "get_following_feed"
            | "search_tweets" => {
                // アカウントを使うツール。選んだアカウントの設定名とユーザー名を、成功・失敗のどちらの応答にも付ける。
                // 選べなかった（`ACCOUNT_*`）ときは、呼び出しが指定した設定名だけを付ける。
                let selected = match self.accounts.get_x_account(account).await {
                    Ok(selected) => selected,
                    Err(mut error) => {
                        if let Some(account) = account {
                            error.details = with_field(error.details, "account", json!(account));
                        }
                        return Err(error);
                    }
                };
                let result = self
                    .account_tool(name, &selected, input, cancel, deadline)
                    .await;
                stamp_account(result, &selected)
            }
            "list_accounts" => self.list_accounts().await,
            _ => Err(internal_error()),
        }
    }

    /// アカウントを使うツールの本体（アカウントは選択済み）。
    async fn account_tool(
        &self,
        name: &str,
        selected: &XAccount,
        input: &Value,
        cancel: CancellationToken,
        deadline: PostDeadline,
    ) -> Result<Value> {
        match name {
            "browser_snapshot" | "browser_action" => {
                self.browser_step(name, selected, input, cancel).await
            }
            "post_tweet" => self.post_tweet(selected, input, cancel, deadline).await,
            "check_session" => self.check_session(selected, cancel).await,
            "login_account" => self.login_account(selected, cancel).await,
            _ => self.read_tool(name, selected, input, cancel).await,
        }
    }
}

/// `details` が（オブジェクトでなければ作り直して）オブジェクトになるようにして、欄を1つ足す。
fn with_field(details: Value, key: &str, value: Value) -> Value {
    let mut details = if details.is_object() {
        details
    } else {
        json!({})
    };
    details[key] = value;
    details
}

/// 選んだアカウントの設定名（`account`）とユーザー名（`userName`）を、成功・失敗のどちらの応答にも付ける。
/// 複数のアカウントを使うとき、どのアカウントの結果かを AI と利用者が確かめられるようにするため。
fn stamp_account(result: Result<Value>, selected: &XAccount) -> Result<Value> {
    match result {
        Ok(mut value) => {
            if let Some(object) = value.as_object_mut() {
                object.insert("account".to_owned(), json!(selected.account));
                object.insert("userName".to_owned(), json!(selected.user_name));
            }
            Ok(value)
        }
        Err(mut error) => {
            account_check::name_login_account(&mut error, &selected.account);
            let details = with_field(
                std::mem::take(&mut error.details),
                "account",
                json!(selected.account),
            );
            error.details = with_field(details, "userName", json!(selected.user_name));
            Err(error)
        }
    }
}

fn internal_error() -> AppError {
    AppError::new("INTERNAL_ERROR", "The operation failed.")
}

/// 検証済みの読み取り 1 回分（ツールごとの入力）
enum ReadJob {
    Search(read::SearchRequest),
    Profile(read::ProfileRequest),
    Following(read::FollowingRequest),
    Tweets(read::TweetsRequest),
}

impl ReadJob {
    fn from_input(tool: &str, input: &Value) -> Result<Self> {
        Ok(match tool {
            "search_tweets" => Self::Search(read::SearchRequest::from_input(input)?),
            "get_my_posts" => Self::Profile(read::ProfileRequest::from_input(input)?),
            "get_following_feed" => Self::Following(read::FollowingRequest::from_input(input)?),
            "get_tweets" => Self::Tweets(read::TweetsRequest::from_input(input)?),
            _ => return Err(internal_error()),
        })
    }

    /// Chrome で読む（同期。`spawn_blocking` の中で呼ぶ）
    fn run(&self, ctx: &read::ReadContext) -> Result<Value> {
        match self {
            Self::Search(request) => read::search_tweets(ctx, request),
            Self::Profile(request) => read::get_my_posts(ctx, request),
            Self::Following(request) => read::get_following_feed(ctx, request),
            Self::Tweets(request) => read::get_tweets(ctx, request),
        }
    }
}

/// 集めた X の拒否文面（伏字済み）を保存する。結果が同じ段階の失敗なら、固定の分類もその失敗の欄から写し、
/// 保存できたときだけ失敗の詳細に `rejectionTextRecorded: true` を付ける（文面は応答へ返さない）。
async fn save_rejections(
    root: PathBuf,
    target: RejectionTarget<'_>,
    captured: Vec<post::CapturedRejection>,
    result: &mut Result<Value>,
    weighted: usize,
    media: (compose::MediaKind, usize),
) {
    for item in captured {
        let entry = rejection_entry(&item, target, result.as_ref().err(), weighted, media);
        let saved = rejection_log::append(root.clone(), entry).await;
        if let Err(error) = result
            && saved
            && error.details["stage"] == item.stage
        {
            error.details["rejectionTextRecorded"] = json!(true);
        }
    }
}

/// 拒否の記録が、どのアカウントのものか。
#[derive(Clone, Copy)]
struct RejectionTarget<'a> {
    /// 記録する設定名（ユーザー名を含むときは `<user>`。[`recorded_account`]）
    label: &'a str,
}

/// 記録の形（応答由来の欄は捕捉値、残りはここで足す）。本文・Cookie・要求ヘッダー・media_id などは入れない。
/// `error` が同じ段階の失敗なら、その固定の欄（code・分類・X のコード）を写す。
/// 記録する account は設定名だけ（ユーザー名やそのハッシュは書かない）。
fn rejection_entry(
    item: &post::CapturedRejection,
    target: RejectionTarget<'_>,
    error: Option<&AppError>,
    weighted: usize,
    media: (compose::MediaKind, usize),
) -> Value {
    let mut entry = item.capture.to_value();
    let Some(object) = entry.as_object_mut() else {
        return Value::Null;
    };
    let mut put = |key: &str, value: Value| {
        object.insert(key.to_owned(), value);
    };
    put("tool", json!("post_tweet"));
    put("account", json!(target.label));
    put("stage", json!(item.stage));
    let upload = compose::is_upload_stage(item.stage);
    put(
        "endpoint",
        json!(if upload {
            "upload.x.com"
        } else {
            "CreateTweet"
        }),
    );
    put("postAttempted", json!(!upload));
    put("httpStatus", json!(item.http_status));
    if let Some(error) = error.filter(|e| e.details["stage"] == item.stage) {
        put("code", json!(error.code));
        for key in ["rejectionReasons", "rejectionReasonSource", "xErrorCode"] {
            if !error.details[key].is_null() {
                put(key, error.details[key].clone());
            }
        }
        if upload && !error.details["uploadAttempts"].is_null() {
            put("uploadAttempt", error.details["uploadAttempts"].clone());
        }
    }
    put("weightedLength", json!(weighted));
    let (kind, count) = media;
    let video = kind == compose::MediaKind::Video;
    put("imageCount", json!(if video { 0 } else { count }));
    if video {
        put("videoCount", json!(count));
    }
    entry
}

/// 記録する設定名。X のユーザー名と（大文字小文字を無視して）同じか、伏せる値を含むなら `<user>`。
fn recorded_account(account: &str, user_name: Option<&str>, values: &[String]) -> String {
    let lower = account.to_lowercase();
    let is_user = user_name.is_some_and(|name| name.to_lowercase() == lower);
    let has_value = values
        .iter()
        .filter(|value| value.chars().count() >= 4)
        .any(|value| lower.contains(&value.to_lowercase()));
    if is_user || has_value {
        "<user>".to_owned()
    } else {
        account.to_owned()
    }
}

fn rpc_error(id: Value, code: i64, message: &str) -> Value {
    json!({"jsonrpc":"2.0", "id":id, "error":{"code":code,"message":message}})
}
/// stdio の読み書き失敗を表す共通エラー。原因の詳細は標準出力・診断へ出さない。
fn mcp_failed() -> AppError {
    AppError::new("MCP_FAILED", "MCP communication failed.")
}

async fn write_response(writer: &Mutex<tokio::io::Stdout>, response: &Value) -> Result<()> {
    let mut bytes = serde_json::to_vec(response).map_err(|_| mcp_failed())?;
    bytes.push(b'\n');
    let mut output = writer.lock().await;
    output.write_all(&bytes).await.map_err(|_| mcp_failed())?;
    output.flush().await.map_err(|_| mcp_failed())
}

pub async fn run_stdio(options: Options) -> Result<()> {
    // Setup（Velopack）導入版だけ、更新の確認・取得（適用はしない）と登録のやり直しを別スレッドで始める。
    // 標準出力には何も書かず、MCP の応答も待たせない。管理外のビルド（開発・プラグイン・fixture）では何もしない。
    crate::app_update::spawn_background();
    let browser = BrowserHost::new(options.state_directory.clone());
    let server = Arc::new(Server {
        browser,
        accounts: AccountStore::new(
            options.secrets_path,
            options.profile,
            options.state_directory,
        ),
        sessions: SessionStore::new(),
        stop_paths: std::sync::Mutex::new(Vec::new()),
    });
    // 起動時の掃除: 前のプロセスが強制終了で残したタブ（記録した pid がもういないもの）と、そのために残った
    // 画面なしの Chrome を閉じる。片付ける対象が無ければ Chrome に触れない。標準出力へは何も出さない。
    let reaper = {
        let host = server.browser.clone();
        tokio::task::spawn_blocking(move || host.reap_stale(&CancelSignal::never()))
    };
    // 無操作の期限を過ぎた残りタブを閉じる（呼び出しのたびにも閉じる）
    let sweeper = {
        let server = server.clone();
        tokio::spawn(async move {
            let period = (interactive::idle_ttl() / 4)
                .clamp(Duration::from_millis(100), Duration::from_secs(30));
            loop {
                tokio::time::sleep(period).await;
                server.sweep().await;
            }
        })
    };
    let writer = Arc::new(Mutex::new(tokio::io::stdout()));
    let requests = Arc::new(Mutex::new(HashMap::<String, CancellationToken>::new()));
    let mut tasks = JoinSet::new();
    let served = serve_stdio(&server, &writer, &requests, &mut tasks).await;
    // どの終わり方でも（入力の終わり・読み書きの失敗・入力が長すぎる）、実行中の呼び出しを取り消し、
    // 残したタブを閉じてから返す（画面なしの Chrome がログイン済みのまま残らないように）。
    for cancel in requests.lock().await.values() {
        cancel.cancel();
    }
    while tasks.join_next().await.is_some() {}
    sweeper.abort();
    let _ = reaper.await;
    server.close_tabs(server.sessions.drain()).await;
    served
}

/// stdio の読み取りと応答のループ。呼び出しは `tasks` に積む。終わり方によらず後片付けは呼び出し側が行う
async fn serve_stdio(
    server: &Arc<Server>,
    writer: &Arc<Mutex<tokio::io::Stdout>>,
    requests: &Arc<Mutex<HashMap<String, CancellationToken>>>,
    tasks: &mut JoinSet<Result<()>>,
) -> Result<()> {
    let mut input = BufReader::new(tokio::io::stdin());
    let mut initialized = false;
    loop {
        let mut line = Vec::new();
        // read_until自体の無制限確保を避け、改行前に上限を確認する。
        let mut eof = false;
        loop {
            let chunk = input.fill_buf().await.map_err(|_| mcp_failed())?;
            if chunk.is_empty() {
                eof = true;
                break;
            }
            let take = chunk
                .iter()
                .position(|byte| *byte == b'\n')
                .map(|position| position + 1)
                .unwrap_or(chunk.len());
            if line.len() + take > 2 * 1024 * 1024 {
                return Err(AppError::new("MCP_FAILED", "The MCP input is too long."));
            }
            line.extend_from_slice(&chunk[..take]);
            let complete = chunk[take - 1] == b'\n';
            input.consume(take);
            if complete {
                break;
            }
        }
        if eof && line.is_empty() {
            break;
        }
        let request: Value = match serde_json::from_slice(&line) {
            Ok(value) => value,
            Err(_) => {
                write_response(writer, &rpc_error(Value::Null, -32700, "Parse error")).await?;
                continue;
            }
        };
        let id = request.get("id").cloned();
        let method = request["method"].as_str().unwrap_or_default();
        if request["jsonrpc"] != "2.0"
            || method.is_empty()
            || id
                .as_ref()
                .is_some_and(|id| !(id.is_string() || id.is_i64() || id.is_u64()))
        {
            write_response(
                writer,
                &rpc_error(id.unwrap_or(Value::Null), -32600, "Invalid Request"),
            )
            .await?;
            continue;
        }
        if id.is_none() {
            if method == "notifications/cancelled"
                && let Some(cancel_id) = request["params"].get("requestId")
                && let Some(cancel) = requests.lock().await.get(&cancel_id.to_string())
            {
                cancel.cancel();
            }
            continue;
        }
        let id = id.unwrap();
        let response = match method {
            "initialize" => {
                initialized = true;
                let proposed = request["params"]["protocolVersion"]
                    .as_str()
                    .unwrap_or_default();
                let protocol = if ["2024-11-05", "2025-03-26", "2025-06-18", "2025-11-25"]
                    .contains(&proposed)
                {
                    proposed
                } else {
                    "2025-11-25"
                };
                json!({"jsonrpc":"2.0","id":id,"result":{"protocolVersion":protocol,"capabilities":{"tools":{"listChanged":true}},"serverInfo":{"name":"plumivox","version":env!("CARGO_PKG_VERSION")}}})
            }
            "ping" => json!({"jsonrpc":"2.0","id":id,"result":{}}),
            _ if !initialized => rpc_error(id, -32000, "Server is not initialized"),
            "tools/list" => json!({"jsonrpc":"2.0","id":id,"result":{"tools":tool_definitions()}}),
            "tools/call" => {
                let name = request["params"]["name"]
                    .as_str()
                    .unwrap_or_default()
                    .to_owned();
                let definition = tool_definitions()
                    .as_array()
                    .unwrap()
                    .iter()
                    .find(|tool| tool["name"] == name);
                let Some(definition) = definition else {
                    write_response(writer, &rpc_error(id, -32602, "Unknown tool")).await?;
                    continue;
                };
                let empty = json!({});
                let arguments = request["params"].get("arguments").unwrap_or(&empty);
                let input = match validate(arguments, &definition["inputSchema"]) {
                    Ok(input) => input,
                    Err(_) => {
                        write_response(writer, &rpc_error(id, -32602, "Invalid tool arguments"))
                            .await?;
                        continue;
                    }
                };
                let cancel = CancellationToken::new();
                let key = id.to_string();
                let mut pending = requests.lock().await;
                if pending.len() >= 64 || pending.contains_key(&key) {
                    drop(pending);
                    write_response(
                        writer,
                        &rpc_error(id, -32600, "Request limit or duplicate id"),
                    )
                    .await?;
                    continue;
                }
                pending.insert(key.clone(), cancel.clone());
                drop(pending);
                let server = server.clone();
                let writer = writer.clone();
                let requests = requests.clone();
                tasks.spawn(async move {
                    let result = match server.call(&name, &input, cancel.clone()).await {
                        Ok(result) => json!({"content":[{"type":"text","text":result.to_string()}],"structuredContent":result}),
                        Err(error) => {
                            let mut error_value = error.value();
                            if name == "post_tweet" && error.code != "INTERNAL_ERROR" {
                                let object = error_value.as_object_mut().unwrap();
                                object.entry("stage").or_insert(json!("pre_send"));
                                object.entry("postAttempted").or_insert(json!(false));
                                object.entry("uploadAttempts").or_insert(json!(0));
                            }
                            let result = json!({"error":error_value});
                            json!({"isError":true,"content":[{"type":"text","text":result.to_string()}]})
                        }
                    };
                    #[cfg(feature = "test-fixture")]
                    crate::test_support::end_call(&name, &result);
                    let sent = if cancel.is_cancelled() { Ok(()) } else {
                        write_response(&writer, &json!({"jsonrpc":"2.0","id":id,"result":result})).await
                    };
                    requests.lock().await.remove(&key);
                    sent
                });
                while tasks.try_join_next().is_some() {}
                continue;
            }
            _ => rpc_error(id, -32601, "Method not found"),
        };
        write_response(writer, &response).await?;
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn tool_schema(name: &str) -> &'static Value {
        let tool = tool_definitions()
            .as_array()
            .unwrap()
            .iter()
            .find(|tool| tool["name"] == name)
            .unwrap();
        &tool["inputSchema"]
    }

    mod tool_definitions {
        use super::*;

        #[test]
        fn every_tool_has_a_name() {
            let unnamed = super::super::tool_definitions()
                .as_array()
                .unwrap()
                .iter()
                .filter(|tool| !tool["name"].is_string())
                .count();
            assert_eq!(unnamed, 0);
        }

        #[test]
        fn post_tweet_refuses_an_empty_text() {
            let schema = tool_schema("post_tweet");
            assert_eq!(validate(&json!({"text":"", "images":[]}), schema), Err(()));
        }

        #[test]
        fn post_tweet_drops_a_password_and_defaults_the_images() {
            let schema = tool_schema("post_tweet");
            let input = validate(
                &json!({"text":"hello", "password":"do-not-forward"}),
                schema,
            );
            assert_eq!(input, Ok(json!({"text":"hello", "images":[]})));
        }

        #[test]
        fn login_account_takes_only_an_optional_account() {
            let schema = tool_schema("login_account");
            assert_eq!(validate(&json!({}), schema), Ok(json!({})));
            assert_eq!(
                validate(&json!({"account":"main","password":"x"}), schema),
                Ok(json!({"account":"main"}))
            );
            assert_eq!(validate(&json!({"account":""}), schema), Err(()));
        }

        #[test]
        fn get_tweets_refuses_non_ascii_digits_in_an_id() {
            let schema = tool_schema("get_tweets");
            assert_eq!(validate(&json!({"tweetIds":["١٢٣"]}), schema), Err(()));
        }
    }

    mod validate {
        use super::*;

        fn check(input: Value, schema: Value) -> std::result::Result<Value, ()> {
            super::super::validate(&input, &schema)
        }

        #[test]
        fn a_value_outside_the_enum_is_refused() {
            let schema = json!({"type":"string","enum":["a","b"]});
            assert_eq!(check(json!("c"), schema), Err(()));
        }

        #[test]
        fn a_value_in_the_enum_is_kept() {
            let schema = json!({"type":"string","enum":["a","b"]});
            assert_eq!(check(json!("b"), schema), Ok(json!("b")));
        }

        #[test]
        fn a_type_that_is_missing_or_unknown_is_refused() {
            assert_eq!(check(json!(1), json!({})), Err(()));
            assert_eq!(check(json!(1), json!({"type":"null"})), Err(()));
        }

        mod object {
            use super::*;

            fn schema() -> Value {
                json!({
                    "type":"object",
                    "properties":{
                        "name":{"type":"string"},
                        "flag":{"type":"boolean","default":false},
                        "note":{"type":"string"}
                    },
                    "required":["name"]
                })
            }

            #[test]
            fn a_non_object_is_refused() {
                assert_eq!(check(json!(["name"]), schema()), Err(()));
            }

            #[test]
            fn unknown_properties_are_discarded() {
                let input = json!({"name":"x","unknown":"discard"});
                assert_eq!(check(input, schema()), Ok(json!({"name":"x","flag":false})));
            }

            #[test]
            fn a_given_property_wins_over_its_default() {
                assert_eq!(
                    check(json!({"name":"x","flag":true}), schema()),
                    Ok(json!({"name":"x","flag":true}))
                );
            }

            #[test]
            fn a_missing_required_property_is_refused() {
                assert_eq!(check(json!({}), schema()), Err(()));
            }

            #[test]
            fn a_property_that_fails_its_schema_refuses_the_object() {
                assert_eq!(check(json!({"name":1}), schema()), Err(()));
            }

            #[test]
            fn an_object_schema_without_properties_gives_an_empty_object() {
                assert_eq!(
                    check(json!({"a":1}), json!({"type":"object"})),
                    Ok(json!({}))
                );
            }
        }

        mod string {
            use super::*;

            #[test]
            fn a_non_string_is_refused() {
                assert_eq!(check(json!(1), json!({"type":"string"})), Err(()));
            }

            #[test]
            fn a_text_that_matches_the_pattern_is_kept() {
                let schema = json!({"type":"string","pattern":"\\A\\d+\\z"});
                assert_eq!(check(json!("123"), schema), Ok(json!("123")));
            }

            #[test]
            fn a_text_that_misses_the_pattern_is_refused() {
                let schema = json!({"type":"string","pattern":"\\A\\d+\\z"});
                assert_eq!(check(json!("12a"), schema), Err(()));
            }

            #[test]
            fn a_pattern_is_matched_as_ascii_only() {
                let schema = json!({"type":"string","pattern":"\\A\\d+\\z"});
                assert_eq!(check(json!("١٢٣"), schema), Err(()));
            }

            #[test]
            fn a_pattern_that_does_not_compile_refuses_the_text() {
                let schema = json!({"type":"string","pattern":"["});
                assert_eq!(check(json!("1"), schema), Err(()));
            }

            #[test]
            fn the_length_is_counted_in_utf16_units() {
                let schema = json!({"type":"string","maxLength":2});
                assert_eq!(check(json!("😀"), schema.clone()), Ok(json!("😀")));
                assert_eq!(check(json!("😀a"), schema), Err(()));
            }

            #[test]
            fn a_text_shorter_than_the_minimum_is_refused() {
                let schema = json!({"type":"string","minLength":2});
                assert_eq!(check(json!("a"), schema.clone()), Err(()));
                assert_eq!(check(json!("ab"), schema), Ok(json!("ab")));
            }
        }

        mod boolean {
            use super::*;

            #[test]
            fn a_boolean_is_kept() {
                assert_eq!(
                    check(json!(false), json!({"type":"boolean"})),
                    Ok(json!(false))
                );
            }

            #[test]
            fn a_non_boolean_is_refused() {
                assert_eq!(check(json!("true"), json!({"type":"boolean"})), Err(()));
            }
        }

        mod number {
            use super::*;

            #[test]
            fn a_non_number_is_refused() {
                assert_eq!(check(json!("1"), json!({"type":"integer"})), Err(()));
            }

            #[test]
            fn an_integer_schema_refuses_a_fraction() {
                assert_eq!(check(json!(1.5), json!({"type":"integer"})), Err(()));
            }

            #[test]
            fn an_integer_written_as_a_float_is_passed_on_as_an_integer() {
                let value = check(json!(20.0), json!({"type":"integer"})).unwrap();
                assert_eq!(value.as_u64(), Some(20));
            }

            #[test]
            fn a_number_schema_accepts_a_fraction() {
                assert_eq!(check(json!(1.5), json!({"type":"number"})), Ok(json!(1.5)));
            }

            #[test]
            fn the_minimum_and_maximum_are_inclusive() {
                let schema = json!({"type":"integer","minimum":1,"maximum":3});
                let results = [0, 1, 3, 4].map(|n| check(json!(n), schema.clone()).is_ok());
                assert_eq!(results, [false, true, true, false]);
            }
        }

        mod array {
            use super::*;

            #[test]
            fn a_non_array_is_refused() {
                assert_eq!(check(json!("a"), json!({"type":"array"})), Err(()));
            }

            #[test]
            fn the_item_count_is_bounded_inclusively() {
                let schema =
                    json!({"type":"array","items":{"type":"integer"},"minItems":1,"maxItems":2});
                let results = [json!([]), json!([1]), json!([1, 2]), json!([1, 2, 3])]
                    .map(|input| check(input, schema.clone()).is_ok());
                assert_eq!(results, [false, true, true, false]);
            }

            #[test]
            fn each_item_is_validated_and_kept_in_order() {
                let schema = json!({"type":"array","items":{"type":"integer"}});
                assert_eq!(check(json!([2, 1]), schema), Ok(json!([2, 1])));
            }

            #[test]
            fn an_item_that_fails_refuses_the_array() {
                let schema = json!({"type":"array","items":{"type":"integer"}});
                assert_eq!(check(json!([1, "2"]), schema), Err(()));
            }
        }
    }
}
