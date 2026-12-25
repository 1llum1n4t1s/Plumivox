//! 投稿手順（`x::post::publish`）を、偽 Chrome（`plumivox-fake-chrome`）の場面ごとに確かめる。本物の Chrome・X は使わない。
//! - 成功・拒否（226・344・429）・不明（5xx・応答なし・要求なし・ID なし）・トーストだけの確認の結果と欄
//! - 1回の呼び出しでの投稿ボタンのクリックは1回、クリック前の失敗は `postAttempted: false` で、クリックは0回
//! - ログイン切れ・別アカウント・想定外の覆い・画像の失敗は、何も送らずに止まる
//! - 画像は一時フォルダーへ写して選ばせ、終わったら片付ける
//! - クリックの後にタブを移動しない（`Page.navigate` は1回だけ）。結果に Cookie・生の文面を出さない

#[path = "support/fake_chrome.rs"]
mod fake_chrome;

use std::path::PathBuf;
use std::sync::Once;

use plumivox::browser::cancel::CancelSignal;
use plumivox::browser::host::BrowserHost;
use plumivox::x::compose::{ValidatedPost, validate};
use plumivox::x::post::{PostDeadline, PostRequest, PostRun, publish};
use serde_json::{Value, json};
use tokio_util::sync::CancellationToken;

use fake_chrome::{TempState, calls, methods, read_trace};

const USER: &str = "alice";
const TEXT: &str = "hello from the fake browser";

fn init() {
    static ONCE: Once = Once::new();
    ONCE.call_once(|| {
        // SAFETY: 他のスレッドが環境変数を読む前（各テストの最初）に、全テスト共通の値を1回だけ設定する
        unsafe { std::env::set_var("PLUMIVOX_POST_RESPONSE_WAIT_MS", "1500") };
    });
}

struct Scene {
    state: TempState,
    run: PostRun,
    trace: Vec<Value>,
}

impl Scene {
    fn staging(&self) -> PathBuf {
        self.state.path().join("staging")
    }

    /// 投稿ボタンの座標への mousePressed の回数
    fn post_clicks(&self) -> usize {
        calls(&self.trace, "Input.dispatchMouseEvent")
            .iter()
            .filter(|c| {
                let p = &c["params"];
                let x = p["x"].as_f64().unwrap_or(-1.0);
                let y = p["y"].as_f64().unwrap_or(-1.0);
                p["type"] == "mousePressed"
                    && (600.0..=680.0).contains(&x)
                    && (200.0..=240.0).contains(&y)
            })
            .count()
    }

    fn error(&self) -> &plumivox::error::AppError {
        self.run.result.as_ref().expect_err("the post should fail")
    }

    fn leftovers(&self) -> usize {
        std::fs::read_dir(self.staging())
            .map(|d| d.count())
            .unwrap_or(0)
    }
}

fn text_post() -> ValidatedPost {
    validate(&json!({"text": TEXT})).unwrap()
}

fn png_post(state: &TempState, count: usize) -> ValidatedPost {
    let mut paths = Vec::new();
    for i in 0..count {
        let path = state.path().join(format!("source-{i}.png"));
        let mut bytes = vec![137, 80, 78, 71, 13, 10, 26, 10];
        bytes.extend_from_slice(&[i as u8; 16]);
        std::fs::write(&path, bytes).unwrap();
        paths.push(path.display().to_string());
    }
    validate(&json!({"text": TEXT, "images": paths})).unwrap()
}

fn run_scene_with(
    scenario: &str,
    cancel: &CancelSignal,
    make_post: impl FnOnce(&TempState) -> ValidatedPost,
) -> Scene {
    init();
    let state = TempState::new();
    let post = make_post(&state);
    let host = BrowserHost::new(Some(state.path()));
    let dir = host.profile_dir(USER).unwrap();
    std::fs::write(
        dir.join("fake-scenario.txt"),
        format!("{scenario},user={USER}"),
    )
    .unwrap();
    let staging = state.path().join("staging");
    let run = publish(
        &host,
        &PostRequest {
            deadline: PostDeadline::start(std::time::Instant::now()),
            rejection: None,
            user_name: USER,
            post: &post,
            staging_root: &staging,
        },
        cancel,
    );
    // 想定外の画面で止まるとタブを残す（AI の続き用）。試験の中で誰も閉じないと偽 Chrome が上限の時間まで
    // 残るので、残したタブがあれば閉じる（`TempState` の後始末が、偽 Chrome の終了を待つ）。
    if let Some(kept) = &run.kept {
        host.close_kept_tabs(
            USER,
            std::slice::from_ref(&kept.target_id),
            &CancelSignal::never(),
        )
        .expect("close the kept tab");
    }
    let trace = read_trace(&dir);
    Scene { state, run, trace }
}

fn run_scene(scenario: &str) -> Scene {
    run_scene_with(scenario, &CancelSignal::never(), |_| text_post())
}

fn assert_no_secrets(scene: &Scene) {
    let text = format!("{:?}", scene.run.result);
    for secret in [
        "fake-cookie",
        "fake automation text",
        "fake limit text",
        "fake rate text",
    ] {
        assert!(!text.contains(secret), "{secret}");
    }
}

#[test]
fn a_successful_post_clicks_once_and_reports_the_id() {
    let scene = run_scene("post-ok");
    let value = scene.run.result.as_ref().expect("the post should succeed");
    assert_eq!(value["tweetId"], "1234567890");
    assert_eq!(value["url"], "https://x.com/i/status/1234567890");
    assert_eq!(value["confirmedBy"], "response");
    assert_eq!(value["weightedLength"], TEXT.len());
    assert!(scene.run.record);
    assert_eq!(scene.post_clicks(), 1);
    // 本文は Input.insertText で 1 文字ずつ入れる（スクリプトへ埋め込まない）。つなげると本文と同じ
    let typed = calls(&scene.trace, "Input.insertText");
    assert_eq!(typed.len(), TEXT.chars().count());
    let joined: String = typed
        .iter()
        .map(|c| c["params"]["text"].as_str().unwrap())
        .collect();
    assert_eq!(joined, TEXT);
    // マウスは投稿欄・投稿ボタンのそれぞれへ複数段で動かしてから押す
    assert!(calls(&scene.trace, "Input.dispatchMouseEvent").len() > 2 * 8);
    // 移動はホームへの1回だけ（クリックの後に移動・再読込しない）
    assert_eq!(calls(&scene.trace, "Page.navigate").len(), 1);
    assert!(calls(&scene.trace, "Page.reload").is_empty());
    let order = methods(&scene.trace);
    let position = |name: &str| order.iter().position(|m| m == name).unwrap();
    assert!(position("Page.enable") < position("Page.navigate"));
    assert!(position("Network.enable") < position("Page.navigate"));
    assert!(position("Page.navigate") < position("Input.insertText"));
    assert_no_secrets(&scene);
}

#[test]
fn x_rejections_are_classified_by_numeric_code_and_status() {
    for (scenario, code, reason, x_code, status) in [
        (
            "post-226",
            "API_REJECTED",
            "automation_suspected",
            Some(226),
            200,
        ),
        ("post-344", "API_REJECTED", "daily_limit", Some(344), 200),
        ("post-429", "API_HTTP_ERROR", "rate_limit", Some(88), 429),
    ] {
        let scene = run_scene(scenario);
        let error = scene.error();
        assert_eq!(error.code, code, "{scenario}");
        assert_eq!(
            error.details["rejectionReasons"],
            json!([reason]),
            "{scenario}"
        );
        assert_eq!(error.details["xHttpStatus"], status, "{scenario}");
        assert_eq!(error.details["xRejected"], true, "{scenario}");
        assert_eq!(error.details["postAttempted"], true, "{scenario}");
        assert_eq!(error.details["stage"], "post_creation", "{scenario}");
        assert!(error.details["nextStep"].is_string(), "{scenario}");
        if let Some(x_code) = x_code {
            assert_eq!(error.details["xErrorCode"], x_code, "{scenario}");
        }
        assert!(scene.run.record, "{scenario}");
        assert_eq!(scene.post_clicks(), 1, "{scenario}");
        assert_no_secrets(&scene);
    }
}

#[test]
fn an_unconfirmed_result_is_never_a_success() {
    for scenario in [
        "post-5xx",
        "post-noresponse",
        "post-norequest",
        "post-no-id",
    ] {
        let scene = run_scene(scenario);
        let error = scene.error();
        assert_eq!(error.code, "POST_UNCERTAIN", "{scenario}");
        assert_eq!(error.details["postAttempted"], true, "{scenario}");
        assert!(error.details["nextStep"].is_string(), "{scenario}");
        assert!(scene.run.record, "{scenario}");
        // 自動で再送しない: クリックは1回のまま
        assert_eq!(scene.post_clicks(), 1, "{scenario}");
        assert_eq!(calls(&scene.trace, "Page.navigate").len(), 1, "{scenario}");
    }
}

#[test]
fn a_toast_confirms_only_when_the_response_body_is_unreadable() {
    let scene = run_scene("post-toast-only");
    let value = scene
        .run
        .result
        .as_ref()
        .expect("the toast should confirm the post");
    assert_eq!(value["tweetId"], "777");
    assert_eq!(value["confirmedBy"], "toast");
    assert_eq!(scene.post_clicks(), 1);
}

#[test]
fn failures_before_the_click_send_nothing_and_are_not_recorded() {
    for (scenario, code) in [
        ("login-wall", "SESSION_REQUIRED"),
        ("account-mismatch", "ACCOUNT_MISMATCH"),
        ("boost-sheet", "BROWSER_UNEXPECTED_SCREEN"),
    ] {
        let scene = run_scene(scenario);
        let error = scene.error();
        assert_eq!(error.code, code, "{scenario}");
        assert_eq!(error.details["postAttempted"], false, "{scenario}");
        assert_eq!(error.details["stage"], "browser_prepare", "{scenario}");
        assert!(!scene.run.record, "{scenario}");
        assert_eq!(scene.post_clicks(), 0, "{scenario}");
        assert!(
            calls(&scene.trace, "Input.insertText").is_empty(),
            "{scenario}"
        );
        // 想定外の画面だけがタブを残す（止まった時点のパスも覚える）。試験の中で閉じ、閉じたことを確かめる
        let stuck = code == "BROWSER_UNEXPECTED_SCREEN";
        assert_eq!(scene.run.kept.is_some(), stuck, "{scenario}");
        assert_eq!(scene.run.kept_path.is_some(), stuck, "{scenario}");
        assert!(
            !calls(&scene.trace, "Target.closeTarget").is_empty(),
            "{scenario}"
        );
    }
    let wall = run_scene("login-wall");
    let step = wall.error().details["nextStep"]
        .as_str()
        .unwrap()
        .to_string();
    assert!(step.contains("login_account") && !step.contains("plumivox --login"));
    assert!(step.contains("Do not give up silently"));
}

#[test]
fn a_composer_that_disappears_after_the_click_reports_its_step_and_page_area() {
    for (scenario, code, area, kept) in [
        ("composer-vanish", "BROWSER_UNEXPECTED_SCREEN", "home", true),
        (
            "composer-to-compose",
            "BROWSER_UNEXPECTED_SCREEN",
            "compose",
            false,
        ),
        (
            "composer-to-account",
            "HUMAN_CHECK_REQUIRED",
            "humanCheck",
            false,
        ),
    ] {
        let scene = run_scene(scenario);
        let error = scene.error();
        assert_eq!(error.code, code, "{scenario}");
        assert_eq!(error.details["composerStep"], "afterClick", "{scenario}");
        assert_eq!(error.details["pageArea"], area, "{scenario}");
        assert_eq!(error.details["postAttempted"], false, "{scenario}");
        assert_eq!(error.details["stage"], "browser_prepare", "{scenario}");
        let expected = if code == "HUMAN_CHECK_REQUIRED" {
            "human check"
        } else {
            "disappeared after it was clicked"
        };
        assert!(error.message.contains(expected), "{scenario}");
        assert!(error.details["nextStep"].is_string() == (code == "HUMAN_CHECK_REQUIRED"));
        assert!(!scene.run.record, "{scenario}");
        // タブを残すのは、許可された場所（/home）のままのときだけ
        assert_eq!(scene.run.kept.is_some(), kept, "{scenario}");
        assert_eq!(scene.post_clicks(), 0, "{scenario}");
        assert!(
            calls(&scene.trace, "Input.insertText").is_empty(),
            "{scenario}"
        );
    }
}

#[test]
fn an_account_switch_after_typing_stops_at_the_final_check_without_a_click() {
    let scene = run_scene("switch-after-typing");
    let error = scene.error();
    assert_eq!(error.code, "ACCOUNT_MISMATCH");
    assert_eq!(error.details["postAttempted"], false);
    assert_eq!(error.details["stage"], "browser_prepare");
    assert!(error.details["nextStep"].is_string());
    assert!(!scene.run.record);
    assert_eq!(scene.post_clicks(), 0);
    // 入力までは進んでいる（クリック直前の照合で止まった）
    assert_eq!(
        calls(&scene.trace, "Input.insertText").len(),
        TEXT.chars().count()
    );
}

#[test]
fn a_post_created_by_another_account_is_account_mismatch_with_the_id_and_is_recorded() {
    let scene = run_scene("post-other-author");
    let error = scene.error();
    assert_eq!(error.code, "ACCOUNT_MISMATCH");
    assert_eq!(error.details["postAttempted"], true);
    assert_eq!(error.details["stage"], "post_creation");
    assert_eq!(error.details["tweetId"], "1234567890");
    assert!(error.details["nextStep"].is_string());
    assert!(scene.run.record);
    assert_eq!(scene.post_clicks(), 1);
    assert_no_secrets(&scene);
}

#[test]
fn a_multiline_post_sends_enter_for_each_line_break_and_clicks_once() {
    let text = "one\n\ntwo";
    let scene = run_scene_with("post-ok", &CancelSignal::never(), |_| {
        validate(&json!({"text": text})).unwrap()
    });
    scene.run.result.as_ref().expect("the post should succeed");
    let enters = calls(&scene.trace, "Input.dispatchKeyEvent")
        .iter()
        .filter(|c| c["params"]["key"] == "Enter" && c["params"]["type"] == "keyDown")
        .count();
    assert_eq!(enters, 2);
    assert_eq!(scene.post_clicks(), 1);
}

#[test]
fn a_human_check_at_the_account_check_stops_at_once_without_a_click() {
    let scene = run_scene("human-check");
    let error = scene.error();
    assert_eq!(error.code, "HUMAN_CHECK_REQUIRED");
    assert_eq!(error.details["postAttempted"], false);
    assert_eq!(error.details["stage"], "browser_prepare");
    assert!(error.details["nextStep"].is_string());
    assert!(!scene.run.record);
    assert!(scene.run.kept.is_none());
    assert_eq!(scene.post_clicks(), 0);
}

#[test]
fn a_post_button_that_moved_before_the_click_is_not_pressed() {
    let scene = run_scene("post-button-shifts");
    let error = scene.error();
    assert_eq!(error.code, "BROWSER_UNEXPECTED_SCREEN");
    assert_eq!(error.details["postAttempted"], false);
    assert!(!scene.run.record);
    assert_eq!(scene.post_clicks(), 0);
}

#[test]
fn a_composer_that_moved_is_not_clicked() {
    // 移動の前からずれている場面と、マウスを運んだ後にずれる場面
    for scenario in ["composer-covered", "composer-shifts-late"] {
        let scene = run_scene(scenario);
        let error = scene.error();
        assert_eq!(error.code, "BROWSER_UNEXPECTED_SCREEN", "{scenario}");
        assert_eq!(error.details["postAttempted"], false, "{scenario}");
        assert!(!scene.run.record, "{scenario}");
        assert!(
            calls(&scene.trace, "Input.dispatchMouseEvent")
                .iter()
                .all(|c| c["params"]["type"] != "mousePressed"),
            "{scenario}: clicked"
        );
    }
}

#[test]
fn a_human_check_during_the_upload_stops_at_once_as_an_image_failure() {
    let scene = run_scene_with("human-check-on-upload", &CancelSignal::never(), |s| {
        png_post(s, 1)
    });
    let error = scene.error();
    assert_eq!(error.code, "HUMAN_CHECK_REQUIRED");
    assert_eq!(error.details["stage"], "image_upload");
    assert_eq!(error.details["postAttempted"], false);
    assert_eq!(error.details["uploadAttempts"], 1);
    // 画像は送ったので「何も送っていない」とは言わない
    assert!(error.message.ends_with("The post was not sent."));
    assert!(scene.run.record);
    assert!(scene.run.kept.is_none());
    assert_eq!(scene.post_clicks(), 0);
}

#[test]
fn a_cancelled_call_stops_before_the_click() {
    let token = CancellationToken::new();
    token.cancel();
    let scene = run_scene_with("post-ok", &CancelSignal::new(token), |_| text_post());
    let error = scene.error();
    assert_eq!(error.code, "CANCELLED_BEFORE_POST");
    assert_eq!(error.details["postAttempted"], false);
    assert!(!scene.run.record);
    assert_eq!(scene.post_clicks(), 0);
}

#[test]
fn images_are_staged_selected_and_cleaned_up() {
    let scene = run_scene_with("post-ok", &CancelSignal::never(), |s| png_post(s, 2));
    assert!(scene.run.result.is_ok(), "{:?}", scene.run.result);
    let files = scene
        .trace
        .iter()
        .find(|e| e["event"] == "files")
        .expect("the files were selected");
    assert_eq!(files["count"], 2);
    // 選んだ時点で、2つとも存在していた
    assert_eq!(files["existing"], 2);
    assert_eq!(calls(&scene.trace, "DOM.setFileInputFiles").len(), 1);
    assert_eq!(scene.post_clicks(), 1);
    // 一時フォルダーは終わったら消える
    assert_eq!(scene.leftovers(), 0);
}

#[test]
fn an_upload_failure_stops_before_the_click_and_is_recorded_as_an_image_failure() {
    let scene = run_scene_with("upload-fail", &CancelSignal::never(), |s| png_post(s, 1));
    let error = scene.error();
    assert_eq!(error.code, "IMAGE_UPLOAD_FAILED");
    assert_eq!(error.details["stage"], "image_upload");
    assert_eq!(error.details["postAttempted"], false);
    assert!(scene.run.record);
    assert_eq!(scene.post_clicks(), 0);
    // 再試行しない: 画像の選択は1回
    assert_eq!(calls(&scene.trace, "DOM.setFileInputFiles").len(), 1);
    assert_eq!(scene.leftovers(), 0);
}

#[test]
fn a_local_staging_failure_sends_nothing_and_is_not_recorded() {
    let scene = run_scene_with("post-ok", &CancelSignal::never(), |s| {
        // 状態ルートの staging が通常のファイルなので、画像を写せない（X へは何も送らない）
        std::fs::write(s.path().join("staging"), b"not a directory").unwrap();
        png_post(s, 2)
    });
    let error = scene.error();
    assert_eq!(error.code, "IMAGE_UPLOAD_FAILED");
    assert_eq!(error.details["postAttempted"], false);
    assert_eq!(error.details["uploadAttempts"], 0);
    assert!(!scene.run.record);
    assert_eq!(scene.post_clicks(), 0);
    assert!(calls(&scene.trace, "DOM.setFileInputFiles").is_empty());
}

#[test]
fn a_stop_after_the_images_were_sent_is_recorded_and_keeps_no_tab() {
    let scene = run_scene_with("sheet-after-upload", &CancelSignal::never(), |s| {
        png_post(s, 1)
    });
    let error = scene.error();
    assert_eq!(error.code, "BROWSER_UNEXPECTED_SCREEN");
    // 画像を送った後なので、画像の段階として記録し、タブは残さない
    assert_eq!(error.details["stage"], "image_upload");
    assert_eq!(error.details["postAttempted"], false);
    assert_eq!(error.details["uploadAttempts"], 1);
    assert!(scene.run.record);
    assert!(scene.run.kept.is_none() && scene.run.kept_path.is_none());
    assert_eq!(calls(&scene.trace, "DOM.setFileInputFiles").len(), 1);
    assert_eq!(scene.post_clicks(), 0);
    assert!(!calls(&scene.trace, "Target.closeTarget").is_empty());
    assert_eq!(scene.leftovers(), 0);
}
