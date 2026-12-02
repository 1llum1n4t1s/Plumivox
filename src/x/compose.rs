//! 投稿内容の検証（加重文字数・画像）。ブラウザ・通信に依存しない。
// client_emoji.txt is generated from emoji-regex 11.0.0, mapping UTF-16 units
// to plane-1 scalars. Its license follows:
// Copyright Mathias Bynens <https://mathiasbynens.be/>
// Permission is hereby granted, free of charge, to any person obtaining a copy
// of this software and associated documentation files (the "Software"), to deal
// in the Software without restriction, including without limitation the rights
// to use, copy, modify, merge, publish, distribute, sublicense, and/or sell copies
// of the Software, and to permit persons to whom the Software is furnished to do
// so, subject to the following conditions:
// The above copyright notice and this permission notice shall be included in
// all copies or substantial portions of the Software.
// THE SOFTWARE IS PROVIDED "AS IS", WITHOUT WARRANTY OF ANY KIND, EXPRESS OR
// IMPLIED, INCLUDING BUT NOT LIMITED TO THE WARRANTIES OF MERCHANTABILITY,
// FITNESS FOR A PARTICULAR PURPOSE AND NONINFRINGEMENT. IN NO EVENT SHALL THE
// AUTHORS OR COPYRIGHT HOLDERS BE LIABLE FOR ANY CLAIM, DAMAGES OR OTHER
// LIABILITY, WHETHER IN AN ACTION OF CONTRACT, TORT OR OTHERWISE, ARISING FROM,
// OUT OF OR IN CONNECTION WITH THE SOFTWARE OR THE USE OR OTHER DEALINGS IN THE
// SOFTWARE.
use crate::error::{AppError, Result};
use regex::Regex;
use serde_json::{Value, json};
use std::{io::Read, path::Path, sync::OnceLock};
use unicode_normalization::UnicodeNormalization;

/// 画像 1 枚の大きさの上限（バイト）
pub const MAX_IMAGE: usize = 5 * 1024 * 1024;
/// 1 回の投稿に付けられる画像の枚数
pub const MAX_IMAGES: usize = 4;
/// 本文の長さの上限（UTF-16 の単位数）。投稿欄の値をこの長さまでしか読み取れず、超えると照合できないため
/// Chrome を起動する前に断る（加重文字数の上限とは別。長い URL は短く数えられる）
pub const MAX_TEXT_UNITS: usize = 4000;

fn err(code: &str, message: &str) -> AppError {
    AppError::new(code, message)
}

/// 検証済みの画像（PNG か JPEG）
#[derive(Debug, Clone)]
pub struct Image {
    pub bytes: Vec<u8>,
    pub mime: &'static str,
    /// 一時フォルダーへ写すときの固定名（`image.png` か `image.jpg`）
    pub name: &'static str,
}

/// 検証済みの投稿内容
#[derive(Debug, Clone)]
pub struct ValidatedPost {
    pub text: String,
    pub weighted: usize,
    pub images: Vec<Image>,
}

/// 入力（`text` と `images`）を検証する。ファイルを読むため同期で、非同期の文脈では `spawn_blocking` で呼ぶ
pub fn validate(input: &Value) -> Result<ValidatedPost> {
    let text = input["text"].as_str().unwrap_or("");
    if text.encode_utf16().count() > MAX_TEXT_UNITS {
        return Err(err(
            "INVALID_TEXT",
            "The post text is too long to enter and verify in the browser. The post was not sent. Shorten the text and call post_tweet again.",
        ));
    }
    let weighted = weighted_text(text)?;
    let mut images = Vec::new();
    if let Some(list) = input.get("images") {
        let list = list
            .as_array()
            .ok_or_else(|| err("INVALID_IMAGE", "Specify absolute paths for images."))?;
        if list.len() > MAX_IMAGES {
            return Err(err("INVALID_IMAGE", "Attach at most 4 images."));
        }
        for path in list {
            images.push(read_image(path.as_str().unwrap_or(""))?);
        }
    }
    Ok(ValidatedPost {
        text: text.into(),
        weighted,
        images,
    })
}

pub fn read_image(path: &str) -> Result<Image> {
    if !Path::new(path).is_absolute() {
        return Err(err("INVALID_IMAGE", "Specify absolute paths for images."));
    }
    let invalid = || err("INVALID_IMAGE", "The image file could not be read.");
    let file = std::fs::File::open(path).map_err(|_| invalid())?;
    let info = file.metadata().map_err(|_| invalid())?;
    if !info.is_file() || info.len() < 4 || info.len() > MAX_IMAGE as u64 {
        return Err(err(
            "INVALID_IMAGE",
            "Images must be PNG or JPEG files of 5 MiB or less.",
        ));
    }
    let mut bytes = Vec::new();
    file.take((MAX_IMAGE + 1) as u64)
        .read_to_end(&mut bytes)
        .map_err(|_| invalid())?;
    if bytes.len() > MAX_IMAGE {
        return Err(err("INVALID_IMAGE", "Images must be 5 MiB or less."));
    }
    let png = bytes.starts_with(&[137, 80, 78, 71, 13, 10, 26, 10]);
    let jpeg = bytes.starts_with(&[255, 216, 255]);
    if !png && !jpeg {
        return Err(err("INVALID_IMAGE", "Specify a PNG or JPEG image."));
    }
    Ok(Image {
        bytes,
        mime: if png { "image/png" } else { "image/jpeg" },
        name: if png { "image.png" } else { "image.jpg" },
    })
}

pub fn weighted_text(text: &str) -> Result<usize> {
    use twitter_text::extractor::{Extract, Extractor};
    let invalid = || {
        err(
            "INVALID_TEXT",
            "The post text must not be empty and must be within X's weighted length of 280.",
        )
    };
    if text.trim().is_empty() {
        return Err(invalid());
    }
    let normalized: String = text.nfc().collect();
    // Apply v3 weights directly. The Rust parser's emoji segmentation differs
    // for adjacent newer sequences; the bundled Unicode 17 data is authoritative.
    fn character_weight(c: char) -> usize {
        match c as u32 {
            0..=0x10ff | 0x2000..=0x200d | 0x2010..=0x201f | 0x2032..=0x2037 => 1,
            _ => 2,
        }
    }
    if normalized
        .chars()
        .any(|c| matches!(c, '\u{fffe}' | '\u{feff}' | '\u{ffff}'))
    {
        return Err(invalid());
    }
    let mut weight: usize = normalized.chars().map(character_weight).sum();
    let urls = Extractor::new().extract_urls_with_indices(&normalized);
    // Preserve the original UTF-16 regex exactly by mapping every code unit to
    // a scalar in plane 1. Every mapped scalar occupies four UTF-8 bytes.
    static EMOJI: OnceLock<Regex> = OnceLock::new();
    let matcher = EMOJI.get_or_init(|| {
        Regex::new(include_str!("client_emoji.txt")).expect("bundled emoji expression")
    });
    let units = normalized.encode_utf16().collect::<Vec<_>>();
    for url in &urls {
        let url_weight: usize = url.value.chars().map(character_weight).sum();
        weight = weight - url_weight + 23;
    }
    let mapped: String = units
        .iter()
        .map(|u| char::from_u32(0x10000 + *u as u32).unwrap())
        .collect();
    for m in matcher.find_iter(&mapped) {
        let start = m.start() / 4;
        let end = m.end() / 4;
        let (scalar_count, emoji_weight) = char::decode_utf16(units[start..end].iter().copied())
            .try_fold((0usize, 0usize), |(count, total), scalar| {
                let scalar = scalar.map_err(|_| invalid())?;
                Ok::<_, AppError>((count + 1, total + character_weight(scalar)))
            })?;
        if scalar_count == 1
            || urls
                .iter()
                .any(|u| start < (u.end as usize) && end > (u.start as usize))
        {
            continue;
        }
        weight = weight - emoji_weight + 2;
    }
    if weight > 280 {
        return Err(err(
            "INVALID_TEXT",
            "The post text exceeds X's weighted length of 280. The post was not sent. Shorten it by at least excessWeightedLength weighted characters (ask the user first if they wrote the exact text) and call post_tweet again. Each URL counts as 23, and Japanese, Chinese, and Korean characters and each emoji count as 2.",
        )
        .with_details(json!({
            "weightedLength": weight,
            "maxWeightedLength": 280,
            "excessWeightedLength": weight - 280
        })));
    }
    if weight == 0 {
        return Err(invalid());
    }
    Ok(weight)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::test_dir::TestDir;

    const PNG_HEADER: [u8; 8] = [137, 80, 78, 71, 13, 10, 26, 10];
    const JPEG_HEADER: [u8; 3] = [255, 216, 255];

    fn failure(result: Result<impl std::fmt::Debug>) -> (String, String) {
        let e = result.unwrap_err();
        (e.code, e.message)
    }

    fn image_file(dir: &TestDir, name: &str, bytes: &[u8]) -> String {
        let path = dir.join(name);
        std::fs::write(&path, bytes).unwrap();
        path.to_string_lossy().into_owned()
    }

    mod validate {
        use super::*;

        #[test]
        fn text_too_long_for_the_composer_is_refused_even_when_the_weight_fits() {
            // 長い URL は 23 と数えるので加重文字数は収まるが、投稿欄で照合できない長さは断る。
            let url =
                |len: usize| json!({"text": format!("https://example.com/{}", "a".repeat(len))});
            assert_eq!(
                failure(validate(&url(MAX_TEXT_UNITS))),
                (
                    "INVALID_TEXT".into(),
                    "The post text is too long to enter and verify in the browser. The post was not sent. Shorten the text and call post_tweet again.".into()
                )
            );
            assert!(validate(&url(MAX_TEXT_UNITS - 100)).is_ok());
        }

        #[test]
        fn images_that_are_not_a_list() {
            let input = json!({"text": "hello", "images": "C:/a.png"});
            assert_eq!(
                failure(validate(&input)),
                (
                    "INVALID_IMAGE".into(),
                    "Specify absolute paths for images.".into()
                )
            );
        }

        #[test]
        fn five_images_are_refused_before_any_file_is_read() {
            let input = json!({"text": "hello", "images": vec!["a.png"; 5]});
            assert_eq!(
                failure(validate(&input)),
                ("INVALID_IMAGE".into(), "Attach at most 4 images.".into())
            );
        }

        #[test]
        fn text_with_two_images_keeps_the_order_and_the_weight() {
            let dir = TestDir::new("compose-validate");
            let jpeg = image_file(&dir, "a.jpg", &[&JPEG_HEADER[..], &[0]].concat());
            let png = image_file(&dir, "b.png", &PNG_HEADER);
            let post = validate(&json!({"text": "あa", "images": [jpeg, png]})).unwrap();
            assert_eq!(
                (
                    post.text.as_str(),
                    post.weighted,
                    post.images.iter().map(|i| i.name).collect::<Vec<_>>()
                ),
                ("あa", 3, vec!["image.jpg", "image.png"])
            );
        }

        #[test]
        fn text_without_images() {
            let post = validate(&json!({"text": "hello"})).unwrap();
            assert_eq!(
                (post.text.as_str(), post.weighted, post.images.len()),
                ("hello", 5, 0)
            );
        }
    }

    mod read_image {
        use super::*;

        #[test]
        fn a_relative_path() {
            assert_eq!(
                failure(read_image("relative.png")),
                (
                    "INVALID_IMAGE".into(),
                    "Specify absolute paths for images.".into()
                )
            );
        }

        #[test]
        fn a_missing_file() {
            let dir = TestDir::new("compose-image");
            let path = dir.join("missing.png").to_string_lossy().into_owned();
            assert_eq!(
                failure(read_image(&path)),
                (
                    "INVALID_IMAGE".into(),
                    "The image file could not be read.".into()
                )
            );
        }

        #[test]
        fn a_file_shorter_than_a_signature() {
            let dir = TestDir::new("compose-image");
            let path = image_file(&dir, "tiny.png", &PNG_HEADER[..3]);
            assert_eq!(
                failure(read_image(&path)),
                (
                    "INVALID_IMAGE".into(),
                    "Images must be PNG or JPEG files of 5 MiB or less.".into()
                )
            );
        }

        #[test]
        fn a_png_over_5_mib() {
            let dir = TestDir::new("compose-image");
            let mut bytes = PNG_HEADER.to_vec();
            bytes.resize(MAX_IMAGE + 1, 0);
            let path = image_file(&dir, "big.png", &bytes);
            assert_eq!(
                failure(read_image(&path)),
                (
                    "INVALID_IMAGE".into(),
                    "Images must be PNG or JPEG files of 5 MiB or less.".into()
                )
            );
        }

        #[test]
        fn a_gif() {
            let dir = TestDir::new("compose-image");
            let path = image_file(&dir, "anim.gif", b"GIF89a-not-a-png-or-jpeg");
            assert_eq!(
                failure(read_image(&path)),
                (
                    "INVALID_IMAGE".into(),
                    "Specify a PNG or JPEG image.".into()
                )
            );
        }

        #[test]
        fn a_png_of_exactly_5_mib() {
            let dir = TestDir::new("compose-image");
            let mut bytes = PNG_HEADER.to_vec();
            bytes.resize(MAX_IMAGE, 0);
            let path = image_file(&dir, "max.png", &bytes);
            let image = read_image(&path).unwrap();
            assert_eq!(
                (image.mime, image.name, image.bytes.len()),
                ("image/png", "image.png", MAX_IMAGE)
            );
        }

        #[test]
        fn a_jpeg() {
            let dir = TestDir::new("compose-image");
            let bytes = [&JPEG_HEADER[..], &[224]].concat();
            let path = image_file(&dir, "photo.jpg", &bytes);
            let image = read_image(&path).unwrap();
            assert_eq!(
                (image.mime, image.name, image.bytes),
                ("image/jpeg", "image.jpg", bytes)
            );
        }
    }
    #[test]
    fn weighted_unicode_and_urls() {
        for emoji in ["🫱🏻‍🫲🏽", "🫶🏻", "🙂‍↔️", "🐦‍🔥", "🚶‍➡️", "🇨🇶", "👨‍👩‍👧‍👦"]
        {
            assert_eq!(weighted_text(&emoji.repeat(140)).unwrap(), 280, "{emoji}");
            assert!(weighted_text(&emoji.repeat(141)).is_err(), "{emoji}");
        }
        assert_eq!(
            weighted_text(&format!("あ🫱🏻‍🫲🏽 https://example.com/{}", "a".repeat(400))).unwrap(),
            28
        );
        assert!(weighted_text("🫱🏻‍🫲🏽\u{fffe}").is_err());
        assert!(weighted_text(&format!("https://#️⃣.com/{}", "a".repeat(300))).is_err());
        assert_eq!(weighted_text(&"あ".repeat(140)).unwrap(), 280);
        assert_eq!(weighted_text("e\u{301}").unwrap(), 1);
    }
    #[test]
    fn over_limit_reports_weight_numbers_only_for_excess() {
        for text in ["あ".repeat(141), "😀".repeat(141)] {
            let e = weighted_text(&text).unwrap_err();
            assert_eq!(e.code, "INVALID_TEXT");
            assert_eq!(e.details["weightedLength"], 282);
            assert_eq!(e.details["maxWeightedLength"], 280);
            assert_eq!(e.details["excessWeightedLength"], 2);
        }
        let blank = weighted_text("   ").unwrap_err();
        assert_eq!(blank.code, "INVALID_TEXT");
        assert!(blank.details.get("weightedLength").is_none());
    }
}
