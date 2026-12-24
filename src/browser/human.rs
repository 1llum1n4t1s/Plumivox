//! 人の操作に近い入力: 複数段のマウス移動・1 文字ずつの入力・手順間の短いランダム待ち。
//!
//! 目的は、機械的に一瞬で完了する操作を避けること（X が操作の直後に人間チェックへ移す事象への対処）。
//! 人間チェックの自動突破・指紋の偽装・自動操作の隠蔽は行わない（ここは送る入力の間隔と軌跡だけを変える）。
//!
//! - 乱数は既存依存の `rand`。暗号用ではなく、間隔・軌跡のばらつきだけに使う
//! - 待ちは取消を見ながら行う（`CancelSignal::sleep`）
//! - 入力の合計時間には上限があり、長文は 1 文字あたりの間隔を縮めて上限に収める
//! - 試験用ビルド（`test-fixture`）では待ちの既定を 0 にし、環境変数 `PLUMIVOX_HUMAN_PACE_PERCENT`（0〜100）で割合を指定できる。
//!   待ちを 0 にしても、マウス移動・文字ごとの入力の CDP 呼び出しは同じ回数だけ送る

use std::time::{Duration, Instant};

use super::BrowserError;
use super::cancel::CancelSignal;
use super::page::CdpPage;
use super::script::{Point, Rect};

type Result<T> = std::result::Result<T, BrowserError>;

/// 本文の入力にかける合計時間の上限（超える長文は文字ごとの間隔を縮める）
pub const TYPING_BUDGET: Duration = Duration::from_secs(20);
/// 文字ごとの間隔の平均（ミリ秒）
const TYPING_MEAN_MS: f64 = 85.0;
/// マウス移動の段数の範囲
const MOVE_STEPS: std::ops::RangeInclusive<u32> = 8..=14;

/// 待ちの縮尺（%）。製品のビルドは常に 100
fn pace_percent() -> u64 {
    if cfg!(feature = "test-fixture") {
        std::env::var("PLUMIVOX_HUMAN_PACE_PERCENT")
            .ok()
            .and_then(|v| v.parse::<u64>().ok())
            .map_or(0, |p| p.min(100))
    } else {
        100
    }
}

/// 待ちの縮尺を掛けた時間
pub fn scaled(duration: Duration) -> Duration {
    duration * pace_percent() as u32 / 100
}

/// `min_ms`〜`max_ms` のランダムな時間だけ、取消を見ながら待つ
pub fn pause(cancel: &CancelSignal, min_ms: u64, max_ms: u64) -> Result<()> {
    let ms = rand::random_range(min_ms..=max_ms);
    cancel.sleep(scaled(Duration::from_millis(ms)))
}

/// 要素の窓（`width`×`height`。0 は不明で切らない）の中の部分のランダムな点。中央寄り（幅・高さの 20〜80%）に取る。
/// 小さすぎる要素は `fallback`（中心）のまま
pub fn random_point(rect: &Rect, fallback: Point, width: u32, height: u32) -> Point {
    let limit = |size: u32| {
        if size == 0 {
            f64::INFINITY
        } else {
            f64::from(size)
        }
    };
    let (left, top) = (rect.x.max(0.0), rect.y.max(0.0));
    let w = (rect.x + rect.w).min(limit(width)) - left;
    let h = (rect.y + rect.h).min(limit(height)) - top;
    if w < 8.0 || h < 8.0 {
        return fallback;
    }
    Point {
        x: left + w * rand::random_range(0.2..0.8),
        y: top + h * rand::random_range(0.2..0.8),
    }
}

/// `target` までマウスを複数段で動かす（ゆるいカーブと緩急をつける。最後の 1 回は `target` ちょうど）
pub fn move_to(page: &CdpPage, target: Point, cancel: &CancelSignal) -> Result<()> {
    let start = Point {
        x: (target.x - rand::random_range(120.0..360.0)).max(1.0),
        y: (target.y + rand::random_range(-160.0..160.0)).max(1.0),
    };
    let bend = rand::random_range(-40.0..40.0);
    let steps = rand::random_range(MOVE_STEPS);
    for i in 1..=steps {
        let point = if i == steps {
            target
        } else {
            curve_point(start, target, bend, f64::from(i) / f64::from(steps))
        };
        page.hover_at(point.x, point.y, cancel)?;
        pause(cancel, 8, 24)?;
    }
    Ok(())
}

/// `start` から `end` への 2 次ベジェ曲線上の点（`t` は 0〜1。緩急は smoothstep）
fn curve_point(start: Point, end: Point, bend: f64, t: f64) -> Point {
    let t = t * t * (3.0 - 2.0 * t);
    let control = Point {
        x: (start.x + end.x) / 2.0 + bend,
        y: (start.y + end.y) / 2.0 - bend,
    };
    let u = 1.0 - t;
    Point {
        x: u * u * start.x + 2.0 * u * t * control.x + t * t * end.x,
        y: u * u * start.y + 2.0 * u * t * control.y + t * t * end.y,
    }
}

/// 本文を 1 文字（絵文字・結合文字の並びは 1 つ）ずつ入れる。文字ごとにランダムな間隔を置き、
/// 合計は `TYPING_BUDGET` に収める。入力はフォーカス中の欄への `Input.insertText` で、
/// サロゲートペア・改行・絵文字の並びを壊さない。`enter_for_newline` が偽（`textarea` の欄）なら改行も文字として入れ、
/// Enter キーを送らない（Enter が送信に割り当てられていても、入力の途中で投稿されないようにする）。
/// `before_enter` は、Enter キーを送る直前に、そこまでに入れた本文を受け取る（かかった時間は入力の合計に数えない）
pub fn type_text(
    page: &CdpPage,
    text: &str,
    enter_for_newline: bool,
    cancel: &CancelSignal,
    before_enter: &mut dyn FnMut(&str) -> Result<()>,
) -> Result<()> {
    let chunks = chunks(text);
    let mut deadline = Instant::now() + scaled(TYPING_BUDGET);
    let mut typed = 0usize;
    for (i, chunk) in chunks.iter().enumerate() {
        if is_newline(chunk) && enter_for_newline {
            let started = Instant::now();
            before_enter(&text[..typed])?;
            deadline += started.elapsed();
            page.press_enter(cancel)?;
        } else if is_newline(chunk) {
            page.insert_text("\n", cancel)?;
        } else {
            page.insert_text(chunk, cancel)?;
        }
        typed += chunk.len();
        let left = chunks.len() - i - 1;
        if left > 0 {
            cancel.sleep(typing_delay(
                deadline.saturating_duration_since(Instant::now()),
                left,
            ))?;
        }
    }
    Ok(())
}

/// 改行の単位か。改行は `Input.insertText` で入れると X の編集欄（Draft.js）でカーソルが先頭へ戻り、
/// 以降の段落が逆順に積まれるため、Enter キーで入れる
pub fn is_newline(chunk: &str) -> bool {
    matches!(chunk, "\n" | "\r\n" | "\r")
}

/// 次の文字までの間隔。残り時間を残りの文字数で割った値を超えず、平均は `TYPING_MEAN_MS`
fn typing_delay(remaining: Duration, left: usize) -> Duration {
    let per_ms = remaining.as_secs_f64() * 1000.0 / left as f64;
    let mean = (TYPING_MEAN_MS * pace_percent() as f64 / 100.0).min(per_ms);
    let ms = (mean * rand::random_range(0.4..1.6)).min(per_ms);
    Duration::from_secs_f64(ms.max(0.0) / 1000.0)
}

/// 本文を「1 回の入力の単位」に分ける。コードポイントごとに分け、ZWJ で繋がる絵文字・異体字選択子・
/// 肌の色・結合文字・国旗（地域記号 2 つ）・キーキャップ・CRLF は 1 つにまとめる（途中で切ると壊れるため）
pub fn chunks(text: &str) -> Vec<&str> {
    let mut out = Vec::new();
    let mut start = 0usize;
    let mut prev: Option<char> = None;
    let mut regional_run = 0usize;
    for (i, c) in text.char_indices() {
        let joins = prev.is_some_and(|p| {
            c == '\u{200D}'
                || p == '\u{200D}'
                || is_extender(c)
                || (p == '\r' && c == '\n')
                || (is_regional(c) && is_regional(p) && regional_run % 2 == 1)
        });
        if !joins && i > 0 {
            out.push(&text[start..i]);
            start = i;
        }
        regional_run = if is_regional(c) { regional_run + 1 } else { 0 };
        prev = Some(c);
    }
    if start < text.len() {
        out.push(&text[start..]);
    }
    out
}

fn is_regional(c: char) -> bool {
    ('\u{1F1E6}'..='\u{1F1FF}').contains(&c)
}

/// 直前の文字に付く文字（異体字選択子・肌の色・結合文字・キーキャップ・タグ文字・濁点の結合）
fn is_extender(c: char) -> bool {
    matches!(c,
        '\u{FE00}'..='\u{FE0F}'
        | '\u{1F3FB}'..='\u{1F3FF}'
        | '\u{0300}'..='\u{036F}'
        | '\u{20E3}'
        | '\u{E0020}'..='\u{E007F}'
        | '\u{3099}' | '\u{309A}')
}

#[cfg(test)]
mod tests {
    use super::{Point, Rect, chunks, is_newline, random_point};

    #[test]
    fn the_random_point_stays_inside_the_window_part_of_the_element() {
        // 下半分が窓（高さ 800）の外、左側が窓の外の欄
        let rect = Rect {
            x: -100.0,
            y: 700.0,
            w: 200.0,
            h: 400.0,
        };
        let fallback = Point { x: 1.0, y: 2.0 };
        for _ in 0..200 {
            let p = random_point(&rect, fallback, 1280, 800);
            assert!((0.0..100.0).contains(&p.x), "{p:?}");
            assert!((700.0..800.0).contains(&p.y), "{p:?}");
        }
        assert_eq!(random_point(&rect, fallback, 1280, 705), fallback);
    }

    #[test]
    fn only_line_breaks_are_sent_as_enter() {
        let parts = chunks("a\n\nb 👇\r\nhttps://x.example\n#t");
        let newlines: Vec<_> = parts.iter().filter(|p| is_newline(p)).collect();
        assert_eq!(newlines, vec![&"\n", &"\n", &"\r\n", &"\n"]);
        assert!(!is_newline("👇") && !is_newline("a"));
    }

    #[test]
    fn chunks_keep_sequences_whole_and_rejoin_to_the_original() {
        let family = "👨\u{200D}👩\u{200D}👧";
        let text = format!("a\r\nあ\u{3099}😀\u{1F3FD}{family}🇯🇵🇺🇸\n1\u{FE0F}\u{20E3}");
        let parts = chunks(&text);
        assert_eq!(
            parts,
            vec![
                "a",
                "\r\n",
                "あ\u{3099}",
                "😀\u{1F3FD}",
                family,
                "🇯🇵",
                "🇺🇸",
                "\n",
                "1\u{FE0F}\u{20E3}"
            ]
        );
        assert_eq!(parts.concat(), text);
        assert!(chunks("").is_empty());
    }
}
