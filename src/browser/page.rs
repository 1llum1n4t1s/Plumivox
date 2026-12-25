//! 1 つのページ（タブ）に対する低レベル操作: スクリプト評価・マウス・キー入力・遷移。
//!
//! 注意点:
//! - クリックは mouseMoved → mousePressed → mouseReleased を clickCount=1 で送る（clickCount が無いと click イベントが起きない）
//! - Runtime.evaluate は returnByValue で値を受け取り、exceptionDetails があれば失敗として扱う
//! - 読み込み完了イベントは、遷移コマンドを送る「前」に待ち始める（取りこぼし防止）
//! - beforeunload の確認ダイアログが出たら遷移を中止する（未保存の変更を勝手に捨てない）
//! - ネットワーク観測の本体は `network.rs`。ここには `Network.enable`・`Network.getResponseBody` の薄い呼び出し口だけを置く

use std::path::PathBuf;
use std::sync::Arc;
use std::time::{Duration, Instant};

use serde_json::{Value, json};

use super::BrowserError;
use super::cancel::CancelSignal;
use super::cdp::{CdpClient, DEFAULT_TIMEOUT};

type Result<T> = std::result::Result<T, BrowserError>;

/// 遷移の load イベントを待つ上限
const NAVIGATION_TIMEOUT: Duration = Duration::from_secs(60);

/// `Network.enable` で Chrome が保持する応答本文の合計の上限（バイト）
const NETWORK_TOTAL_BUFFER: u64 = 100 * 1024 * 1024;
/// 応答 1 件の本文の上限（バイト。10MiB）
pub const NETWORK_RESOURCE_BUFFER: u64 = 10 * 1024 * 1024;

/// `Runtime.evaluate` / `callFunctionOn` の応答に `exceptionDetails` があれば、`JavaScript` エラーへ直す。
/// 例外の説明はページ側の文面を含みうるため、ローカルの診断用の値としてだけ持つ
pub(crate) fn script_exception(result: &Value) -> Option<BrowserError> {
    let ex = result.get("exceptionDetails")?;
    let text = ex
        .get("exception")
        .and_then(|e| e.get("description"))
        .and_then(Value::as_str)
        .or_else(|| ex.get("text").and_then(Value::as_str))
        .unwrap_or("unknown error");
    Some(BrowserError::JavaScript(format!(
        "the in-page script failed: {text}"
    )))
}

/// `Network.getResponseBody` の結果
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ResponseBody {
    pub body: String,
    pub base64_encoded: bool,
}

/// flatten モードで attach したタブ
pub struct CdpPage {
    client: Arc<CdpClient>,
    session_id: String,
    target_id: String,
}

impl CdpPage {
    /// 作る
    pub fn new(client: Arc<CdpClient>, session_id: String, target_id: String) -> CdpPage {
        CdpPage {
            client,
            session_id,
            target_id,
        }
    }

    /// flatten セッション ID
    pub fn session_id(&self) -> &str {
        &self.session_id
    }

    /// ターゲット ID
    pub fn target_id(&self) -> &str {
        &self.target_id
    }

    /// 接続（イベントの購読などに使う）
    pub fn client(&self) -> &Arc<CdpClient> {
        &self.client
    }

    /// このセッション宛てに CDP コマンドを送信する
    pub fn send(
        &self,
        method: &str,
        params: Option<Value>,
        timeout: Duration,
        cancel: &CancelSignal,
    ) -> Result<Value> {
        self.client.send_with_cancel(
            method,
            params,
            Some(&self.session_id),
            timeout,
            Some(cancel),
        )
    }

    /// ページのドメインを有効化する（読み込み・ダイアログのイベントを受けるため）。
    ///
    /// Runtime.enable は呼ばない。Runtime.evaluate は有効化なしで使え、Runtime.enable はページ側から
    /// 自動操作の検知に使われることがあるため（ログインを弾かれる要因を増やさない）。
    pub fn enable(&self, cancel: &CancelSignal) -> Result<()> {
        self.send("Page.enable", None, DEFAULT_TIMEOUT, cancel)
            .map(|_| ())
    }

    /// ネットワークのイベント（`Network.responseReceived` など）を受け取れるようにする。
    /// 応答本文を取れるよう、Chrome が保持する本文の上限を応答 1 件 10MiB に揃える
    pub fn enable_network(&self, cancel: &CancelSignal) -> Result<()> {
        self.send(
            "Network.enable",
            Some(json!({
                "maxTotalBufferSize": NETWORK_TOTAL_BUFFER,
                "maxResourceBufferSize": NETWORK_RESOURCE_BUFFER,
            })),
            DEFAULT_TIMEOUT,
            cancel,
        )
        .map(|_| ())
    }

    /// 応答本文を取る（`Network.getResponseBody`）。読み込み完了前や破棄後は Chrome がエラーを返す
    pub fn get_response_body(
        &self,
        request_id: &str,
        cancel: &CancelSignal,
    ) -> Result<ResponseBody> {
        let mut result = self.send(
            "Network.getResponseBody",
            Some(json!({ "requestId": request_id })),
            DEFAULT_TIMEOUT,
            cancel,
        )?;
        let body = match result.get_mut("body").map(Value::take) {
            Some(Value::String(s)) => s,
            _ => {
                return Err(BrowserError::Cdp(
                    "the response body was not returned".to_string(),
                ));
            }
        };
        let base64_encoded = result
            .get("base64Encoded")
            .and_then(Value::as_bool)
            .unwrap_or(false);
        Ok(ResponseBody {
            body,
            base64_encoded,
        })
    }

    /// ページがフォーカスを持っている扱いにする（操作の前に毎回呼ぶ）。
    ///
    /// Page.bringToFront でウィンドウを前面に出すと、利用者の作業中に Chrome が最前面へ割り込む。
    /// 前面に出さず、フォーカスのエミュレーションだけで入力を届ける。
    pub fn prepare_for_input(&self, cancel: &CancelSignal) -> Result<()> {
        self.send(
            "Emulation.setFocusEmulationEnabled",
            Some(json!({ "enabled": true })),
            DEFAULT_TIMEOUT,
            cancel,
        )
        .map(|_| ())
    }

    /// 今の URL（Target 情報から取る。遷移中でも失敗しにくい）
    pub fn get_url(&self, cancel: &CancelSignal) -> Result<Option<String>> {
        let info = self.client.send_with_cancel(
            "Target.getTargetInfo",
            Some(json!({ "targetId": self.target_id })),
            None,
            DEFAULT_TIMEOUT,
            Some(cancel),
        )?;
        Ok(info
            .get("targetInfo")
            .and_then(|t| t.get("url"))
            .and_then(Value::as_str)
            .map(str::to_string))
    }

    /// 式を評価して値を返す。Promise は待つ。ページ側で例外が起きたら `JavaScript` エラー
    pub fn evaluate(&self, expression: &str, cancel: &CancelSignal) -> Result<Value> {
        let mut result = self.send(
            "Runtime.evaluate",
            Some(json!({
                "expression": expression,
                "returnByValue": true,
                "awaitPromise": true,
                "userGesture": false,
            })),
            Duration::from_secs(20),
            cancel,
        )?;
        if let Some(err) = script_exception(&result) {
            return Err(err);
        }
        // 例外が無いときだけ、評価結果の値を所有権ごと取り出す（大きな戻り値を深いコピーしない）
        Ok(result
            .get_mut("result")
            .and_then(|r| r.get_mut("value"))
            .map(Value::take)
            .unwrap_or(Value::Null))
    }

    /// ビューポート座標 (x, y) へマウスを動かす（ホバーで現れるボタンを出すため。クリックはしない）
    pub fn hover_at(&self, x: f64, y: f64, cancel: &CancelSignal) -> Result<()> {
        self.mouse("mouseMoved", x, y, 0, cancel)
    }

    /// `expression` が返す `input[type=file]` に、ファイルを選んだ扱いにする（`DOM.setFileInputFiles`）。
    ///
    /// 式は要素そのものを返す（`returnByValue: false` で objectId を得る）。パスは CDP の引数で渡し、
    /// ページ内スクリプトには埋め込まない。objectId は使い終えたら `Runtime.releaseObjectGroup` で解放する。
    /// 非表示の入力でも選べる。ファイルの存在確認は呼び出し側（Chrome は存在しないパスをエラーにする）
    pub fn set_file_input_files(
        &self,
        expression: &str,
        files: &[PathBuf],
        cancel: &CancelSignal,
    ) -> Result<()> {
        const GROUP: &str = "plumivox-file-input";
        let result = self.send(
            "Runtime.evaluate",
            Some(json!({
                "expression": expression,
                "returnByValue": false,
                "awaitPromise": false,
                "userGesture": false,
                "objectGroup": GROUP,
            })),
            Duration::from_secs(20),
            cancel,
        )?;
        if let Some(err) = script_exception(&result) {
            let _ = self.release_object_group(GROUP, cancel);
            return Err(err);
        }
        let object_id = result
            .get("result")
            .and_then(|r| r.get("objectId"))
            .and_then(Value::as_str)
            .map(str::to_string);
        let Some(object_id) = object_id else {
            let _ = self.release_object_group(GROUP, cancel);
            return Err(BrowserError::Cdp(
                "the file input element was not returned".to_string(),
            ));
        };
        let paths: Vec<String> = files.iter().map(|p| p.display().to_string()).collect();
        let set = self.send(
            "DOM.setFileInputFiles",
            Some(json!({ "files": paths, "objectId": object_id })),
            Duration::from_secs(30),
            cancel,
        );
        let _ = self.release_object_group(GROUP, cancel);
        set.map(|_| ())
    }

    fn release_object_group(&self, group: &str, cancel: &CancelSignal) -> Result<()> {
        self.send(
            "Runtime.releaseObjectGroup",
            Some(json!({ "objectGroup": group })),
            DEFAULT_TIMEOUT,
            cancel,
        )
        .map(|_| ())
    }

    /// ビューポート座標 (x, y) を左クリックする（実際の入力イベントとして届く）
    pub fn click_at(&self, x: f64, y: f64, cancel: &CancelSignal) -> Result<()> {
        self.mouse("mouseMoved", x, y, 0, cancel)?;
        self.mouse("mousePressed", x, y, 1, cancel)?;
        self.mouse("mouseReleased", x, y, 1, cancel)
    }

    fn mouse(
        &self,
        kind: &str,
        x: f64,
        y: f64,
        click_count: i32,
        cancel: &CancelSignal,
    ) -> Result<()> {
        let mut p = json!({
            "type": kind,
            "x": x,
            "y": y,
            "button": if kind == "mouseMoved" { "none" } else { "left" },
            "buttons": if kind == "mousePressed" { 1 } else { 0 },
        });
        if click_count > 0 {
            p["clickCount"] = json!(click_count);
        }
        self.send("Input.dispatchMouseEvent", Some(p), DEFAULT_TIMEOUT, cancel)
            .map(|_| ())
    }

    /// フォーカス中の欄へ文字列を入れる（選択範囲は置き換わる）。ページには通常の入力として届く
    pub fn insert_text(&self, text: &str, cancel: &CancelSignal) -> Result<()> {
        self.send(
            "Input.insertText",
            Some(json!({ "text": text })),
            Duration::from_secs(30),
            cancel,
        )
        .map(|_| ())
    }

    /// Enter を 1 回押す（投稿欄の改行用。`Input.insertText` の改行は X の編集欄でカーソルが先頭へ戻るため、キー入力で送る）
    pub fn press_enter(&self, cancel: &CancelSignal) -> Result<()> {
        for kind in ["keyDown", "keyUp"] {
            let mut params = json!({
                "type": kind,
                "key": "Enter",
                "code": "Enter",
                "windowsVirtualKeyCode": 13,
                "nativeVirtualKeyCode": 13,
            });
            if kind == "keyDown" {
                params["text"] = json!("\r");
            }
            self.send(
                "Input.dispatchKeyEvent",
                Some(params),
                DEFAULT_TIMEOUT,
                cancel,
            )?;
        }
        Ok(())
    }

    /// 特殊キーを 1 回押す（Delete / Escape など）
    pub fn press_key(
        &self,
        key: &str,
        windows_virtual_key_code: i32,
        cancel: &CancelSignal,
    ) -> Result<()> {
        for kind in ["rawKeyDown", "keyUp"] {
            self.send(
                "Input.dispatchKeyEvent",
                Some(json!({
                    "type": kind,
                    "key": key,
                    "code": key,
                    "windowsVirtualKeyCode": windows_virtual_key_code,
                    "nativeVirtualKeyCode": windows_virtual_key_code,
                })),
                DEFAULT_TIMEOUT,
                cancel,
            )?;
        }
        Ok(())
    }

    /// URL へ移動し、load イベントを待つ。遷移先の文書の loaderId を返す（返らなければ `None`）
    pub fn navigate(&self, url: &str, cancel: &CancelSignal) -> Result<Option<String>> {
        let mut loader = None;
        self.navigate_by(url, None, cancel, &mut loader)?;
        Ok(loader)
    }

    /// `navigate` の、コマンドの応答と load の待ちを合わせて `limit` までに短くする版。
    /// loaderId は、load が時間切れでも返せるように `loader` へ入れる
    pub fn navigate_within(
        &self,
        url: &str,
        limit: Duration,
        cancel: &CancelSignal,
        loader: &mut Option<String>,
    ) -> Result<()> {
        self.navigate_by(url, Instant::now().checked_add(limit), cancel, loader)
    }

    fn navigate_by(
        &self,
        url: &str,
        until: Option<Instant>,
        cancel: &CancelSignal,
        loader: &mut Option<String>,
    ) -> Result<()> {
        self.run_navigation(
            || {
                let res = self.send(
                    "Page.navigate",
                    Some(json!({ "url": url })),
                    until.map_or(DEFAULT_TIMEOUT, |u| {
                        DEFAULT_TIMEOUT.min(u.saturating_duration_since(Instant::now()))
                    }),
                    cancel,
                )?;
                match res.get("errorText").and_then(Value::as_str) {
                    Some(err) if !err.is_empty() => {
                        Err(BrowserError::Cdp(format!("could not open the page: {err}")))
                    }
                    _ => {
                        *loader = res
                            .get("loaderId")
                            .and_then(Value::as_str)
                            .map(str::to_string);
                        Ok(())
                    }
                }
            },
            NAVIGATION_TIMEOUT,
            until,
            cancel,
        )
    }

    /// 読み込み直し、load イベントを待つ
    pub fn reload(&self, cancel: &CancelSignal) -> Result<()> {
        self.run_navigation(
            || {
                self.send(
                    "Page.reload",
                    Some(json!({ "ignoreCache": false })),
                    DEFAULT_TIMEOUT,
                    cancel,
                )
                .map(|_| ())
            },
            NAVIGATION_TIMEOUT,
            None,
            cancel,
        )
    }

    /// 遷移を実行し、load イベントか beforeunload ダイアログのどちらかを待つ。
    /// beforeunload が出たら「留まる」を選んで中止する（未保存の変更を捨てない）
    fn run_navigation(
        &self,
        start: impl FnOnce() -> Result<()>,
        limit: Duration,
        until: Option<Instant>,
        cancel: &CancelSignal,
    ) -> Result<()> {
        // 先に待ち始めてから遷移を送る（イベントの取りこぼし防止）
        let session = self.session_id.clone();
        let sub = self.client.subscribe(move |e| {
            e.session_id.as_deref() == Some(session.as_str())
                && (e.method == "Page.loadEventFired"
                    || (e.method == "Page.javascriptDialogOpening"
                        && e.params.get("type").and_then(Value::as_str) == Some("beforeunload")))
        });

        start()?;

        let deadline = Instant::now() + limit;
        let deadline = until.map_or(deadline, |u| u.min(deadline));
        loop {
            let left = deadline.saturating_duration_since(Instant::now());
            if left.is_zero() {
                return Err(BrowserError::Timeout(
                    "waiting for the CDP event Page.loadEventFired".to_string(),
                ));
            }
            match sub.recv(left, Some(cancel))? {
                Some(e) if e.method == "Page.javascriptDialogOpening" => {
                    self.send(
                        "Page.handleJavaScriptDialog",
                        Some(json!({ "accept": false })),
                        DEFAULT_TIMEOUT,
                        cancel,
                    )?;
                    return Err(BrowserError::Cdp(
                        "navigation was cancelled because there are unsaved changes".to_string(),
                    ));
                }
                Some(_) => return Ok(()),
                None => continue,
            }
        }
    }
}
