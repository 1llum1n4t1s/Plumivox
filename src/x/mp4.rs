//! MP4 の箱（box）だけを読む小さな検査。先頭の `ftyp`、1つだけの `moov`、映像トラック、長さを確かめる。
//! コーデックの判定は X に任せる。壊れた箱の大きさは、親の残りを超えた時点で断る（確保はしない）。

/// 投稿できる動画の長さ（秒）
const MIN_SECONDS_HALVES: u128 = 1;
const MAX_SECONDS: u128 = 140;

/// 使えない理由
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Mp4Error {
    /// 箱の構造が MP4 でない・壊れている
    Structure,
    /// 映像トラックが無い
    NoVideoTrack,
    /// 長さが 0.5〜140 秒の外
    Duration,
    /// 長さを読めない（0・不明値・timescale 0。断片化した MP4 など）
    UnknownDuration,
}

/// 箱を順に読む。`(種類, 中身)` を返し、大きさが壊れていれば `Structure`
fn boxes(mut data: &[u8]) -> Result<Vec<([u8; 4], &[u8])>, Mp4Error> {
    let mut found = Vec::new();
    while !data.is_empty() {
        let header: &[u8; 8] = data.first_chunk().ok_or(Mp4Error::Structure)?;
        let kind = [header[4], header[5], header[6], header[7]];
        let short = u32::from_be_bytes([header[0], header[1], header[2], header[3]]);
        let (size, start) = match short {
            // 0 は親の終わりまで
            0 => (data.len() as u64, 8),
            // 1 は続く 8 バイトが大きさ
            1 => {
                let large = data[8..].first_chunk().ok_or(Mp4Error::Structure)?;
                (u64::from_be_bytes(*large), 16)
            }
            size => (u64::from(size), 8),
        };
        let size = usize::try_from(size).map_err(|_| Mp4Error::Structure)?;
        if size < start || size > data.len() {
            return Err(Mp4Error::Structure);
        }
        found.push((kind, &data[start..size]));
        data = &data[size..];
    }
    Ok(found)
}

fn child<'a>(data: &'a [u8], kind: &[u8; 4]) -> Result<Option<&'a [u8]>, Mp4Error> {
    Ok(boxes(data)?
        .into_iter()
        .find(|(found, _)| found == kind)
        .map(|(_, body)| body))
}

fn be(data: &[u8], at: usize, len: usize) -> Result<u64, Mp4Error> {
    let bytes = data.get(at..at + len).ok_or(Mp4Error::Structure)?;
    Ok(bytes.iter().fold(0, |n, b| (n << 8) | u64::from(*b)))
}

/// `mvhd` の長さが 0.5〜140 秒か
fn check_duration(mvhd: &[u8]) -> Result<(), Mp4Error> {
    let (timescale, duration, unknown) = match mvhd.first() {
        Some(0) => (be(mvhd, 12, 4)?, be(mvhd, 16, 4)?, u64::from(u32::MAX)),
        Some(1) => (be(mvhd, 20, 4)?, be(mvhd, 24, 8)?, u64::MAX),
        _ => return Err(Mp4Error::Structure),
    };
    let (timescale, length) = (u128::from(timescale), u128::from(duration));
    if duration == unknown || duration == 0 || timescale == 0 {
        return Err(Mp4Error::UnknownDuration);
    }
    if length * 2 < timescale * MIN_SECONDS_HALVES || length > timescale * MAX_SECONDS {
        return Err(Mp4Error::Duration);
    }
    Ok(())
}

fn is_video_track(trak: &[u8]) -> Result<bool, Mp4Error> {
    let Some(mdia) = child(trak, b"mdia")? else {
        return Ok(false);
    };
    Ok(child(mdia, b"hdlr")?.is_some_and(|hdlr| hdlr.get(8..12) == Some(b"vide".as_slice())))
}

/// ファイル全体を検査する
pub fn check(data: &[u8]) -> Result<(), Mp4Error> {
    // `ftyp` でないファイルは、箱として読む前に断る
    if data.get(4..8) != Some(b"ftyp".as_slice()) {
        return Err(Mp4Error::Structure);
    }
    let top = boxes(data)?;
    let mut moovs = top.iter().filter(|(kind, _)| kind == b"moov");
    let (Some((_, moov)), None) = (moovs.next(), moovs.next()) else {
        return Err(Mp4Error::Structure);
    };
    let mut video = false;
    for (kind, body) in boxes(moov)? {
        if &kind == b"trak" {
            video |= is_video_track(body)?;
        }
    }
    if !video {
        return Err(Mp4Error::NoVideoTrack);
    }
    check_duration(child(moov, b"mvhd")?.ok_or(Mp4Error::Structure)?)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn boxed(kind: &[u8; 4], body: &[u8]) -> Vec<u8> {
        let mut out = (body.len() as u32 + 8).to_be_bytes().to_vec();
        out.extend_from_slice(kind);
        out.extend_from_slice(body);
        out
    }

    fn mvhd(timescale: u32, duration: u32) -> Vec<u8> {
        let mut body = vec![0u8; 12];
        body.extend_from_slice(&timescale.to_be_bytes());
        body.extend_from_slice(&duration.to_be_bytes());
        boxed(b"mvhd", &body)
    }

    fn track(handler: &[u8; 4]) -> Vec<u8> {
        let mut body = vec![0u8; 8];
        body.extend_from_slice(handler);
        boxed(b"trak", &boxed(b"mdia", &boxed(b"hdlr", &body)))
    }

    fn movie(header: Vec<u8>, handler: &[u8; 4]) -> Vec<u8> {
        let ftyp = boxed(b"ftyp", b"isom");
        let moov = boxed(b"moov", &[header, track(handler)].concat());
        [ftyp, moov].concat()
    }

    #[test]
    fn the_length_must_be_between_half_a_second_and_140_seconds() {
        for (duration, expected) in [
            (499, Err(Mp4Error::Duration)),
            (500, Ok(())),
            (140_000, Ok(())),
            (140_001, Err(Mp4Error::Duration)),
            (u32::MAX, Err(Mp4Error::UnknownDuration)),
            (0, Err(Mp4Error::UnknownDuration)),
        ] {
            let data = movie(mvhd(1000, duration), b"vide");
            assert_eq!(check(&data), expected, "{duration}");
        }
        assert_eq!(
            check(&movie(mvhd(0, 1), b"vide")),
            Err(Mp4Error::UnknownDuration)
        );
    }

    #[test]
    fn a_64_bit_header_and_a_box_to_the_end_are_read() {
        let mut body = vec![1u8, 0, 0, 0];
        body.extend_from_slice(&[0; 16]);
        body.extend_from_slice(&1000u32.to_be_bytes());
        body.extend_from_slice(&14_600u64.to_be_bytes());
        let mut data = movie(boxed(b"mvhd", &body), b"vide");
        // mdat: 大きさ 0（終わりまで）
        data.extend_from_slice(&[0, 0, 0, 0]);
        data.extend_from_slice(b"mdat-payload");
        assert_eq!(check(&data), Ok(()));
    }

    #[test]
    fn broken_structures_are_refused() {
        let good = movie(mvhd(1000, 1000), b"vide");
        let ftyp = boxed(b"ftyp", b"isom");
        let moov = good[ftyp.len()..].to_vec();
        let cases: [Vec<u8>; 7] = [
            moov.clone(),
            ftyp.clone(),
            [ftyp.clone(), moov.clone(), moov].concat(),
            good[..good.len() - 1].to_vec(),
            [
                ftyp.clone(),
                [&u32::MAX.to_be_bytes()[..], b"moov"].concat(),
            ]
            .concat(),
            [
                ftyp.clone(),
                [&1u32.to_be_bytes()[..], b"moov", &[0xff; 8]].concat(),
            ]
            .concat(),
            [ftyp, vec![0, 0, 0, 4, b'f', b'r', b'e', b'e']].concat(),
        ];
        for (index, data) in cases.iter().enumerate() {
            assert_eq!(check(data), Err(Mp4Error::Structure), "case {index}");
        }
    }

    #[test]
    fn a_movie_without_a_video_track_is_refused() {
        assert_eq!(
            check(&movie(mvhd(1000, 1000), b"soun")),
            Err(Mp4Error::NoVideoTrack)
        );
    }
}
