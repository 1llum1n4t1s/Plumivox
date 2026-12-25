//! 公開バケットの旧版清掃（`velopack-publish` が、配信の全工程に成功した後にだけ呼ぶ）と、清掃で旧版の成果物が
//! 消えた後の旧版の再配信を止める版の新旧の検査（`ensure_not_older`。最初の PUT より前に呼ぶ）。
//!
//! 版付きの成果物（`PlumivoxApp-<x.y.z>-full.nupkg`・`PlumivoxApp-<x.y.z>-<channel>-Setup.exe`）は新規作成のみで
//! 増え続けるため、バケットの保存量が無料枠を超えないよう、最新と直前の 1 版だけを残す。清掃は補助であり、
//! 失敗は呼び出し側で警告にとどめる（配信は成功のまま）。何かを消す前に次を全て満たすことを確かめ、
//! 一つでも崩れたら何も消さずにエラーを返す。
//!
//! - 一覧が切り詰められていない・形式が正しい。
//! - 公開済みの `releases.<channel>.json` が今回の版を指し、その参照先が全てバケットにある。
//! - 今回の版がバケットの最新の版である（ロールバック配信では清掃しない）。
//! - 削除するのは既知のキー形式だけで、一覧が指すファイル・固定名・その他のキーは消さない。
//! - 24 時間以内に書かれた・書込み時刻が分からないオブジェクトは消さない（並行する別の版の配信を壊さない）。
use super::{FEED_PREFIX, PublishOptions};
use crate::{Result, r2::Store};
use std::{
    collections::BTreeSet,
    fs,
    time::{SystemTime, UNIX_EPOCH},
};

/// 残す版の数（最新と直前の 1 版）。
const RETAIN_VERSIONS: usize = 2;
/// この秒数より新しく書かれたオブジェクトは消さない。
const RECENT_SECONDS: i64 = 24 * 60 * 60;
/// 公開済み一覧の最大サイズ。
const MAX_MANIFEST: usize = 64 * 1024;

type Version = (u64, u64, u64);

/// 一覧の 1 オブジェクト。`modified` は書込み時刻（UNIX 秒）で、読めなければ None。
#[derive(Debug, PartialEq, Eq)]
pub(super) struct Listed {
    pub(super) key: String,
    pub(super) modified: Option<i64>,
}

/// 公開済みの一覧の最大版が今回の版より新しければ、何も置かずに失敗させる（`--allow-older` で許す）。
/// 旧版のタグでの再実行は、清掃で旧版の nupkg が消えていると版付きの照合で止まらず、固定名の Setup と
/// 一覧が旧版へ置き換わるため、最初の PUT より前に止める。
///
/// 公開済みの一覧の取得に失敗した（通信障害・認証・権限など）場合は、新旧が分からないまま固定名を
/// 置き換えないよう、何も置かずに失敗させる（GET だけが失敗し、続く PUT は成功することがある）。
/// `--allow-older` の指定時は、古い版の配信を許しているので警告つきで通す。
/// 初回配信（404）は通す。取得できたが解釈できない一覧は警告つきで通す（壊れた一覧を新しい版の配信で
/// 直せるようにするため）。
pub(super) fn ensure_not_older(store: &Store, options: &PublishOptions) -> Result {
    let name = format!("releases.{}.json", options.channel);
    let local = fs::read(options.packages.join(&name))?;
    let remote = match store.get_object(&format!("{FEED_PREFIX}{name}"), MAX_MANIFEST) {
        Ok(remote) => remote,
        Err(error) if options.allow_older => {
            eprintln!(
                "警告: 公開済みの一覧を取得できないため、版の新旧を確かめずに配信します: {error}"
            );
            None
        }
        Err(error) => {
            return Err(
                format!("公開済みの一覧を取得できないため、何も置きません: {error}").into(),
            );
        }
    };
    check_not_older(&local, remote.as_deref(), options.allow_older)
}

/// `ensure_not_older` の判定（副作用なし）。今回の一覧が読めなければ失敗にする。
fn check_not_older(local: &[u8], remote: Option<&[u8]>, allow_older: bool) -> Result {
    let published = manifest_assets(local)?
        .into_iter()
        .map(|(_, version)| version)
        .max()
        .ok_or("今回の一覧が空です")?;
    let Some(remote) = remote else {
        return Ok(());
    };
    let current = match manifest_assets(remote) {
        Ok(assets) => assets.into_iter().map(|(_, version)| version).max(),
        Err(error) => {
            eprintln!(
                "警告: 公開済みの一覧を解釈できないため、版の新旧を確かめずに配信します: {error}"
            );
            return Ok(());
        }
    };
    match current {
        Some(current) if current > published => {
            let text = |(major, minor, patch): Version| format!("{major}.{minor}.{patch}");
            if allow_older {
                println!(
                    "公開済みの版（{}）より古い版（{}）を、--allow-olderの指定により配信します",
                    text(current),
                    text(published)
                );
                Ok(())
            } else {
                Err(format!(
                    "公開済みの版（{}）が今回の版（{}）より新しいため、何も置きません（意図したロールバックだけ --allow-older で許可します）",
                    text(current),
                    text(published)
                )
                .into())
            }
        }
        _ => Ok(()),
    }
}

/// 旧版を清掃し、削除した件数を返す。
pub(super) fn prune(store: &Store, options: &PublishOptions) -> Result<usize> {
    let manifest_name = format!("releases.{}.json", options.channel);
    let local = fs::read(options.packages.join(&manifest_name))?;
    let remote = store
        .get_object(&format!("{FEED_PREFIX}{manifest_name}"), MAX_MANIFEST)?
        .ok_or("公開済みの一覧が見つかりません")?;
    let listed = parse_listing(&store.list_objects(FEED_PREFIX)?)?;
    let now = SystemTime::now().duration_since(UNIX_EPOCH)?.as_secs() as i64;
    let targets = plan_prune(
        &options.pack_id,
        &options.channel,
        &listed,
        &local,
        &remote,
        now,
    )?;
    for (done, key) in targets.iter().enumerate() {
        store
            .delete_object(key)
            .map_err(|error| format!("{key}: {error}（{done}件を削除済み）"))?;
    }
    Ok(targets.len())
}

/// S3 の一覧（ListObjectsV2 の XML）を読む。切り詰め・形式の不一致は失敗にする。
pub(super) fn parse_listing(xml: &str) -> Result<Vec<Listed>> {
    if !xml.contains("<ListBucketResult") {
        return Err("一覧の形式が想定と違います".into());
    }
    // 切り詰めが無いことを明示的に確かめる（要素が無い・読めない場合も、全体が見えたとは扱わない）。
    if !xml.contains("<IsTruncated>false</IsTruncated>") {
        return Err("一覧が切り詰められている、または形式が想定と違います".into());
    }
    let contents = regex::Regex::new(r"(?s)<Contents>(.*?)</Contents>")?;
    let key = regex::Regex::new(r"<Key>([^<]*)</Key>")?;
    let modified = regex::Regex::new(r"<LastModified>([^<]*)</LastModified>")?;
    contents
        .captures_iter(xml)
        .map(|entry| -> Result<Listed> {
            let body = &entry[1];
            let key = key.captures(body).ok_or("一覧にKeyの無い項目があります")?[1].to_string();
            Ok(Listed {
                key,
                modified: modified
                    .captures(body)
                    .and_then(|found| epoch_seconds(&found[1])),
            })
        })
        .collect()
}

/// `2026-11-15T11:13:28.665Z` 形式を UNIX 秒にする。読めなければ None。
fn epoch_seconds(text: &str) -> Option<i64> {
    let pattern =
        regex::Regex::new(r"^(\d{4})-(\d{2})-(\d{2})T(\d{2}):(\d{2}):(\d{2})(?:\.\d+)?Z$").ok()?;
    let found = pattern.captures(text)?;
    let number = |index: usize| found[index].parse::<i64>().ok();
    let (year, month, day) = (number(1)?, number(2)?, number(3)?);
    let (hour, minute, second) = (number(4)?, number(5)?, number(6)?);
    if !(1..=12).contains(&month)
        || !(1..=31).contains(&day)
        || hour > 23
        || minute > 59
        || second > 60
    {
        return None;
    }
    // 民間暦から日数への変換（1970-01-01 を 0 とする）。
    let year = if month <= 2 { year - 1 } else { year };
    let era = year.div_euclid(400);
    let year_of_era = year.rem_euclid(400);
    let shifted_month = (month + 9) % 12;
    let day_of_year = (153 * shifted_month + 2) / 5 + day - 1;
    let day_of_era = year_of_era * 365 + year_of_era / 4 - year_of_era / 100 + day_of_year;
    let days = era * 146_097 + day_of_era - 719_468;
    Some(days * 86_400 + hour * 3_600 + minute * 60 + second)
}

fn parse_version(text: &str) -> Result<Version> {
    let pattern = regex::Regex::new(r"^(\d+)\.(\d+)\.(\d+)$")?;
    let found = pattern
        .captures(text)
        .ok_or_else(|| format!("版の形式が想定と違います: {text}"))?;
    Ok((found[1].parse()?, found[2].parse()?, found[3].parse()?))
}

/// 一覧（`releases.<channel>.json`）が指す (ファイル名, 版)。空・形式の不一致は失敗にする。
fn manifest_assets(bytes: &[u8]) -> Result<Vec<(String, Version)>> {
    let value: serde_json::Value = serde_json::from_slice(bytes)?;
    let assets = value["Assets"]
        .as_array()
        .filter(|assets| !assets.is_empty())
        .ok_or("一覧にAssetsがありません")?;
    assets
        .iter()
        .map(|asset| -> Result<(String, Version)> {
            let name = asset["FileName"]
                .as_str()
                .filter(|name| !name.is_empty() && !name.contains('/'))
                .ok_or("一覧のFileNameが不正です")?;
            let version =
                parse_version(asset["Version"].as_str().ok_or("一覧のVersionが不正です")?)?;
            Ok((name.to_string(), version))
        })
        .collect()
}

/// 削除するキーを決める（副作用なし）。条件が一つでも崩れたら何も返さずエラーにする。
/// `local` は今回配信した一覧、`remote` は配信後にバケットから読んだ一覧。
pub(super) fn plan_prune(
    pack_id: &str,
    channel: &str,
    listed: &[Listed],
    local: &[u8],
    remote: &[u8],
    now: i64,
) -> Result<Vec<String>> {
    let published = manifest_assets(local)?
        .into_iter()
        .map(|(_, version)| version)
        .max()
        .ok_or("今回の一覧が空です")?;
    let referenced = manifest_assets(remote)?;
    if !referenced.iter().any(|(_, version)| *version == published) {
        return Err("公開済みの一覧が今回の版を指していません".into());
    }
    let present: BTreeSet<&str> = listed.iter().map(|object| object.key.as_str()).collect();
    for (name, _) in &referenced {
        if !present.contains(format!("{FEED_PREFIX}{name}").as_str()) {
            return Err(format!("一覧が指す{name}がバケットにありません").into());
        }
    }
    let known = regex::Regex::new(&format!(
        r"^{}{}-(\d+)\.(\d+)\.(\d+)-(?:full\.nupkg|{}-Setup\.exe)$",
        regex::escape(FEED_PREFIX),
        regex::escape(pack_id),
        regex::escape(channel)
    ))?;
    let mut versions = BTreeSet::new();
    let mut candidates: Vec<(Version, &Listed)> = Vec::new();
    for object in listed {
        if let Some(found) = known.captures(&object.key) {
            let version = (found[1].parse()?, found[2].parse()?, found[3].parse()?);
            versions.insert(version);
            candidates.push((version, object));
        }
    }
    // ロールバック（古い版の再配信）や並行する新しい版があるときは清掃しない。
    if versions.iter().next_back() != Some(&published) {
        return Err("今回の版がバケットの最新ではないため清掃しません".into());
    }
    let retained: BTreeSet<Version> = versions
        .iter()
        .rev()
        .take(RETAIN_VERSIONS)
        .copied()
        .collect();
    let kept_names: BTreeSet<&str> = referenced.iter().map(|(name, _)| name.as_str()).collect();
    candidates.sort_by(|a, b| (a.0, &a.1.key).cmp(&(b.0, &b.1.key)));
    Ok(candidates
        .into_iter()
        .filter(|(version, object)| {
            !retained.contains(version)
                && !kept_names.contains(&object.key[FEED_PREFIX.len()..])
                && object
                    .modified
                    .is_some_and(|modified| now - modified >= RECENT_SECONDS)
        })
        .map(|(_, object)| object.key.clone())
        .collect())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::velopack::PROD_PACK_ID;

    const OLD: Option<i64> = Some(1_000_000_000);
    const NOW: i64 = 1_000_000_000 + 10 * 86_400;

    fn pair(version: &str) -> [String; 2] {
        [
            format!("velopack/PlumivoxApp-{version}-full.nupkg"),
            format!("velopack/PlumivoxApp-{version}-win-Setup.exe"),
        ]
    }

    fn object(key: &str, modified: Option<i64>) -> Listed {
        Listed {
            key: key.into(),
            modified,
        }
    }

    /// 版ごとの 2 ファイルと固定名を並べた一覧（書込み時刻はすべて OLD）。
    fn bucket(versions: &[&str]) -> Vec<Listed> {
        let mut objects: Vec<Listed> = versions
            .iter()
            .flat_map(|version| pair(version))
            .map(|key| object(&key, OLD))
            .collect();
        for fixed in [
            "velopack/PlumivoxApp-win-Setup.exe",
            "velopack/RELEASES",
            "velopack/assets.win.json",
            "velopack/releases.win.json",
        ] {
            objects.push(object(fixed, OLD));
        }
        objects
    }

    fn manifest(versions: &[&str]) -> Vec<u8> {
        let assets: Vec<String> = versions
            .iter()
            .map(|version| {
                format!(
                    r#"{{"PackageId":"PlumivoxApp","Version":"{version}","Type":"Full","FileName":"PlumivoxApp-{version}-full.nupkg"}}"#
                )
            })
            .collect();
        format!(r#"{{"Assets":[{}]}}"#, assets.join(",")).into_bytes()
    }

    fn plan(listed: &[Listed], local: &[u8], remote: &[u8]) -> Result<Vec<String>> {
        plan_prune(PROD_PACK_ID, "win", listed, local, remote, NOW)
    }

    fn error(result: Result<Vec<String>>) -> String {
        result.unwrap_err().to_string()
    }

    mod plan_prune {
        use super::*;

        #[test]
        fn only_the_newest_two_versions_are_kept() {
            let listed = bucket(&["1.0.0", "1.1.0", "1.2.0", "1.2.1"]);
            let deleted = plan(&listed, &manifest(&["1.2.1"]), &manifest(&["1.2.1"])).unwrap();
            let mut expected = Vec::new();
            expected.extend(pair("1.0.0"));
            expected.extend(pair("1.1.0"));
            assert_eq!(deleted, expected);
        }

        #[test]
        fn versions_are_compared_as_numbers() {
            // 文字列順なら 1.0.10 < 1.0.11 < 1.0.9 となり、1.0.9 を残して 1.0.10 を消してしまう。
            let listed = bucket(&["1.0.9", "1.0.10", "1.0.11"]);
            let deleted = plan(&listed, &manifest(&["1.0.11"]), &manifest(&["1.0.11"])).unwrap();
            assert_eq!(deleted, pair("1.0.9"));
        }

        #[test]
        fn two_versions_leave_nothing_to_delete() {
            let listed = bucket(&["1.0.0", "1.0.1"]);
            let deleted = plan(&listed, &manifest(&["1.0.1"]), &manifest(&["1.0.1"])).unwrap();
            assert_eq!(deleted, Vec::<String>::new());
        }

        #[test]
        fn fixed_names_and_unknown_keys_are_never_deleted() {
            let mut listed = bucket(&["1.0.0", "1.0.1", "1.0.2"]);
            for key in [
                "velopack/PlumivoxApp-1.0.0-delta.nupkg",
                "velopack/PlumivoxApp-1.0.0-full.nupkg.bak",
                "velopack/PlumivoxApp-1.0.0-beta-full.nupkg",
                "velopack/sub/PlumivoxApp-1.0.0-full.nupkg",
                "velopack/OtherApp-1.0.0-full.nupkg",
                "velopack/PlumivoxApp-1.0.0-osx-Setup.exe",
                "PlumivoxApp-1.0.0-full.nupkg",
                "other/PlumivoxApp-1.0.0-full.nupkg",
            ] {
                listed.push(object(key, OLD));
            }
            let deleted = plan(&listed, &manifest(&["1.0.2"]), &manifest(&["1.0.2"])).unwrap();
            assert_eq!(deleted, pair("1.0.0"));
        }

        #[test]
        fn a_file_the_published_manifest_still_names_is_kept() {
            let listed = bucket(&["1.0.0", "1.0.1", "1.0.2"]);
            let remote = manifest(&["1.0.0", "1.0.2"]);
            let deleted = plan(&listed, &manifest(&["1.0.2"]), &remote).unwrap();
            // 1.0.0 の nupkg は一覧が指すので残し、同じ版の Setup だけが消える。
            assert_eq!(deleted, vec!["velopack/PlumivoxApp-1.0.0-win-Setup.exe"]);
        }

        #[test]
        fn an_object_written_within_a_day_is_kept() {
            let mut listed = bucket(&["1.0.0", "1.0.1", "1.0.2"]);
            listed[0].modified = Some(NOW - RECENT_SECONDS + 1);
            let deleted = plan(&listed, &manifest(&["1.0.2"]), &manifest(&["1.0.2"])).unwrap();
            assert_eq!(deleted, vec!["velopack/PlumivoxApp-1.0.0-win-Setup.exe"]);
        }

        #[test]
        fn an_object_written_exactly_a_day_ago_is_deleted() {
            let mut listed = bucket(&["1.0.0", "1.0.1", "1.0.2"]);
            listed[0].modified = Some(NOW - RECENT_SECONDS);
            let deleted = plan(&listed, &manifest(&["1.0.2"]), &manifest(&["1.0.2"])).unwrap();
            assert_eq!(deleted, pair("1.0.0"));
        }

        #[test]
        fn an_object_written_in_the_future_is_kept() {
            let mut listed = bucket(&["1.0.0", "1.0.1", "1.0.2"]);
            listed[0].modified = Some(NOW + 3_600);
            let deleted = plan(&listed, &manifest(&["1.0.2"]), &manifest(&["1.0.2"])).unwrap();
            assert_eq!(deleted, vec!["velopack/PlumivoxApp-1.0.0-win-Setup.exe"]);
        }

        #[test]
        fn an_object_without_a_modified_time_is_kept() {
            let mut listed = bucket(&["1.0.0", "1.0.1", "1.0.2"]);
            listed[1].modified = None;
            let deleted = plan(&listed, &manifest(&["1.0.2"]), &manifest(&["1.0.2"])).unwrap();
            assert_eq!(deleted, vec!["velopack/PlumivoxApp-1.0.0-full.nupkg"]);
        }

        #[test]
        fn republishing_an_older_version_does_not_clean() {
            // 1.0.1 は新しい 2 世代に入るが、バケットには 1.0.2 があるのでロールバックとみなす。
            let listed = bucket(&["1.0.0", "1.0.1", "1.0.2"]);
            let message = error(plan(&listed, &manifest(&["1.0.1"]), &manifest(&["1.0.1"])));
            assert_eq!(message, "今回の版がバケットの最新ではないため清掃しません");
        }

        #[test]
        fn republishing_a_version_outside_the_newest_two_does_not_clean() {
            let listed = bucket(&["1.0.0", "1.0.1", "1.0.2"]);
            assert!(plan(&listed, &manifest(&["1.0.0"]), &manifest(&["1.0.0"])).is_err());
        }

        #[test]
        fn a_published_manifest_that_names_another_version_does_not_clean() {
            let listed = bucket(&["1.0.0", "1.0.1", "1.0.2"]);
            let message = error(plan(&listed, &manifest(&["1.0.2"]), &manifest(&["1.0.1"])));
            assert_eq!(message, "公開済みの一覧が今回の版を指していません");
        }

        #[test]
        fn a_manifest_target_missing_from_the_bucket_does_not_clean() {
            let listed: Vec<Listed> = bucket(&["1.0.0", "1.0.1", "1.0.2"])
                .into_iter()
                .filter(|object| object.key != "velopack/PlumivoxApp-1.0.2-full.nupkg")
                .collect();
            let message = error(plan(&listed, &manifest(&["1.0.2"]), &manifest(&["1.0.2"])));
            assert_eq!(
                message,
                "一覧が指すPlumivoxApp-1.0.2-full.nupkgがバケットにありません"
            );
        }

        #[test]
        fn a_malformed_manifest_does_not_clean() {
            let listed = bucket(&["1.0.0", "1.0.1", "1.0.2"]);
            assert!(plan(&listed, &manifest(&["1.0.2"]), b"not json").is_err());
            assert!(plan(&listed, b"{\"Assets\":[]}", &manifest(&["1.0.2"])).is_err());
            assert!(plan(&listed, &manifest(&["1.0.2"]), b"{}").is_err());
            assert!(
                plan(
                    &listed,
                    &manifest(&["1.0.2"]),
                    br#"{"Assets":[{"Version":"1.0.2","FileName":"../x"}]}"#
                )
                .is_err()
            );
            assert!(
                plan(
                    &listed,
                    br#"{"Assets":[{"Version":"latest","FileName":"a"}]}"#,
                    &manifest(&["1.0.2"])
                )
                .is_err()
            );
        }

        #[test]
        fn another_pack_id_is_not_touched() {
            let listed = bucket(&["1.0.0", "1.0.1", "1.0.2"]);
            // 別の packId の一覧は、今回の版が既知のキーに無いので何も消さない。
            let result = plan_prune(
                "OtherApp",
                "win",
                &listed,
                &manifest(&["1.0.2"]),
                &manifest(&["1.0.2"]),
                NOW,
            );
            assert!(result.is_err());
        }
    }

    mod check_not_older {
        use super::*;

        fn check(local: &[&str], remote: Option<&[&str]>, allow_older: bool) -> Result {
            let remote = remote.map(manifest);
            check_not_older(&manifest(local), remote.as_deref(), allow_older)
        }

        #[test]
        fn a_newer_published_version_is_refused() {
            let message = check(&["1.0.2"], Some(&["1.0.3"]), false)
                .unwrap_err()
                .to_string();
            assert!(message.contains("公開済みの版（1.0.3）"), "{message}");
            assert!(message.contains("今回の版（1.0.2）"), "{message}");
        }

        #[test]
        fn versions_are_compared_as_numbers_here_too() {
            assert!(check(&["1.0.9"], Some(&["1.0.10"]), false).is_err());
            assert!(check(&["1.0.10"], Some(&["1.0.9"]), false).is_ok());
        }

        #[test]
        fn the_same_version_passes() {
            assert!(check(&["1.0.2"], Some(&["1.0.2"]), false).is_ok());
        }

        #[test]
        fn a_newer_version_than_the_published_one_passes() {
            assert!(check(&["1.0.3"], Some(&["1.0.2"]), false).is_ok());
        }

        #[test]
        fn the_newest_published_asset_decides() {
            assert!(check(&["1.0.2"], Some(&["1.0.1", "1.0.3"]), false).is_err());
        }

        #[test]
        fn no_published_manifest_passes() {
            assert!(check(&["1.0.2"], None, false).is_ok());
        }

        #[test]
        fn the_flag_allows_an_older_version() {
            assert!(check(&["1.0.2"], Some(&["1.0.3"]), true).is_ok());
        }

        #[test]
        fn an_unreadable_published_manifest_passes() {
            assert!(check_not_older(&manifest(&["1.0.2"]), Some(b"not json"), false).is_ok());
            assert!(check_not_older(&manifest(&["1.0.2"]), Some(b"{}"), false).is_ok());
        }

        #[test]
        fn an_unreadable_new_manifest_is_refused() {
            assert!(check_not_older(b"not json", None, false).is_err());
        }
    }

    mod parse_listing {
        use super::*;

        fn xml(entries: &str, truncated: &str) -> String {
            format!(
                "<?xml version=\"1.0\" encoding=\"UTF-8\"?><ListBucketResult xmlns=\"http://s3.amazonaws.com/doc/2006-03-01/\"><Name>b</Name><Prefix>velopack/</Prefix><KeyCount>2</KeyCount><MaxKeys>1000</MaxKeys><IsTruncated>{truncated}</IsTruncated>{entries}</ListBucketResult>"
            )
        }

        const ENTRIES: &str = "<Contents><Key>velopack/RELEASES</Key><LastModified>2026-12-11T15:56:49.188Z</LastModified><ETag>\"x\"</ETag><Size>80</Size></Contents><Contents><Key>velopack/a.json</Key><LastModified>broken</LastModified></Contents>";

        #[test]
        fn keys_and_times_are_read() {
            let listed = parse_listing(&xml(ENTRIES, "false")).unwrap();
            assert_eq!(
                listed,
                vec![
                    object("velopack/RELEASES", Some(1_797_004_609)),
                    object("velopack/a.json", None),
                ]
            );
        }

        #[test]
        fn an_empty_listing_is_valid() {
            assert_eq!(parse_listing(&xml("", "false")).unwrap(), vec![]);
        }

        #[test]
        fn a_truncated_listing_is_refused() {
            assert!(parse_listing(&xml(ENTRIES, "true")).is_err());
        }

        #[test]
        fn a_listing_without_the_truncation_flag_is_refused() {
            let text = xml(ENTRIES, "false").replace("<IsTruncated>false</IsTruncated>", "");
            assert!(parse_listing(&text).is_err());
        }

        #[test]
        fn another_document_is_refused() {
            assert!(parse_listing("<Error><Code>AccessDenied</Code></Error>").is_err());
            assert!(parse_listing("").is_err());
        }

        #[test]
        fn an_entry_without_a_key_is_refused() {
            let text = xml("<Contents><Size>1</Size></Contents>", "false");
            assert!(parse_listing(&text).is_err());
        }
    }

    mod epoch_seconds {
        use super::*;

        #[test]
        fn the_unix_epoch_is_zero() {
            assert_eq!(epoch_seconds("1970-01-01T00:00:00Z"), Some(0));
        }

        #[test]
        fn a_leap_year_boundary_is_converted() {
            assert_eq!(epoch_seconds("2000-03-01T00:00:00Z"), Some(951_868_800));
            assert_eq!(epoch_seconds("2024-02-29T12:00:00Z"), Some(1_709_208_000));
        }

        #[test]
        fn fractional_seconds_are_ignored() {
            assert_eq!(
                epoch_seconds("2026-12-11T15:56:49.188Z"),
                epoch_seconds("2026-12-11T15:56:49Z")
            );
        }

        #[test]
        fn an_unreadable_time_is_none() {
            for text in [
                "",
                "2026-12-11",
                "2026-13-11T00:00:00Z",
                "2026-12-32T00:00:00Z",
                "2026-12-11T24:00:00Z",
                "2026-12-11T15:56:49+09:00",
            ] {
                assert_eq!(epoch_seconds(text), None, "{text}");
            }
        }
    }

    /// 実 curl と偽の S3 サーバーで、要求の形と「失敗したら以降を消さない」ことを確かめる。
    mod prune {
        use super::*;
        use crate::velopack::PublishOptions;

        const LISTING_HEAD: &str = "<ListBucketResult><IsTruncated>false</IsTruncated>";

        fn listing_xml(versions: &[&str]) -> Vec<u8> {
            let mut body = String::from(LISTING_HEAD);
            for object in bucket(versions) {
                body.push_str(&format!(
                    "<Contents><Key>{}</Key><LastModified>2020-01-01T00:00:00.000Z</LastModified></Contents>",
                    object.key
                ));
            }
            body.push_str("</ListBucketResult>");
            body.into_bytes()
        }

        fn run(responses: Vec<(&'static str, Vec<u8>)>) -> (Result<usize>, Vec<String>) {
            run_with(responses, false, prune)
        }

        /// 今回の一覧が 1.0.2 のフォルダーに対し、偽サーバーの応答を並べて `action` を実行する。
        fn run_with<T>(
            responses: Vec<(&'static str, Vec<u8>)>,
            allow_older: bool,
            action: impl FnOnce(&Store, &PublishOptions) -> Result<T>,
        ) -> (Result<T>, Vec<String>) {
            let directory = std::env::temp_dir().join(format!(
                "velopack-prune-{}-{}",
                std::process::id(),
                SystemTime::now()
                    .duration_since(UNIX_EPOCH)
                    .unwrap()
                    .as_nanos()
            ));
            fs::create_dir(&directory).unwrap();
            fs::write(directory.join("releases.win.json"), manifest(&["1.0.2"])).unwrap();
            let options = PublishOptions {
                packages: directory.clone(),
                channel: "win".into(),
                pack_id: PROD_PACK_ID.into(),
                dry_run: false,
                allow_older,
            };
            let (store, handle) = crate::r2::tests::server(responses);
            let result = action(&store, &options);
            let requests = handle.join().unwrap();
            fs::remove_dir_all(directory).unwrap();
            let text = requests
                .iter()
                .map(|request| String::from_utf8_lossy(request).to_lowercase())
                .collect();
            (result, text)
        }

        fn guard(
            responses: Vec<(&'static str, Vec<u8>)>,
            allow_older: bool,
        ) -> (Result, Vec<String>) {
            run_with(responses, allow_older, ensure_not_older)
        }

        #[test]
        fn a_newer_published_version_is_refused_after_one_read() {
            let (result, requests) = guard(vec![("200 OK", manifest(&["1.0.3"]))], false);
            assert!(result.unwrap_err().to_string().contains("何も置きません"));
            assert_eq!(requests.len(), 1);
        }

        #[test]
        fn the_published_manifest_is_read_from_the_feed() {
            let (_, requests) = guard(vec![("200 OK", manifest(&["1.0.2"]))], false);
            assert!(requests[0].starts_with("get /velopack/releases.win.json "));
        }

        #[test]
        fn a_newer_published_version_is_allowed_with_the_flag() {
            let (result, _) = guard(vec![("200 OK", manifest(&["1.0.3"]))], true);
            assert!(result.is_ok());
        }

        #[test]
        fn a_missing_published_manifest_is_a_first_publish() {
            let (result, _) = guard(vec![("404 Not Found", vec![])], false);
            assert!(result.is_ok());
        }

        #[test]
        fn a_failed_read_of_the_published_manifest_aborts_before_any_write() {
            for status in ["500 Internal Server Error", "403 Forbidden"] {
                for allow_older in [false, true] {
                    let (result, requests) = guard(vec![(status, vec![])], allow_older);
                    // --allow-older 指定時は、従来どおり警告して進む。
                    assert_eq!(result.is_err(), !allow_older, "{status} {allow_older}");
                    assert_eq!(requests.len(), 1);
                }
            }
        }

        #[test]
        fn an_uninterpretable_published_manifest_does_not_block() {
            let (result, _) = guard(vec![("200 OK", b"not json".to_vec())], false);
            assert!(result.is_ok());
        }

        #[test]
        fn old_versions_are_listed_and_deleted_one_by_one() {
            let (result, requests) = run(vec![
                ("200 OK", manifest(&["1.0.2"])),
                ("200 OK", listing_xml(&["1.0.0", "1.0.1", "1.0.2"])),
                ("204 No Content", vec![]),
                ("204 No Content", vec![]),
            ]);
            assert_eq!(result.unwrap(), 2);
            assert!(requests[0].starts_with("get /velopack/releases.win.json "));
            assert!(requests[1].starts_with("get /?list-type=2&prefix=velopack%2f "));
            assert!(requests[2].starts_with("delete /velopack/plumivoxapp-1.0.0-full.nupkg "));
            assert!(requests[3].starts_with("delete /velopack/plumivoxapp-1.0.0-win-setup.exe "));
        }

        #[test]
        fn a_failed_delete_stops_the_rest() {
            let (result, requests) = run(vec![
                ("200 OK", manifest(&["1.0.2"])),
                ("200 OK", listing_xml(&["1.0.0", "1.0.1", "1.0.2"])),
                ("403 Forbidden", vec![]),
            ]);
            let message = result.unwrap_err().to_string();
            assert!(message.contains("0件を削除済み"), "{message}");
            assert_eq!(requests.len(), 3);
        }

        #[test]
        fn a_refused_listing_deletes_nothing() {
            let (result, requests) = run(vec![
                ("200 OK", manifest(&["1.0.2"])),
                ("403 Forbidden", b"<Error/>".to_vec()),
            ]);
            assert!(result.is_err());
            assert_eq!(requests.len(), 2);
        }

        #[test]
        fn a_truncated_listing_deletes_nothing() {
            let truncated = String::from_utf8(listing_xml(&["1.0.0", "1.0.1", "1.0.2"]))
                .unwrap()
                .replace("<IsTruncated>false", "<IsTruncated>true");
            let (result, requests) = run(vec![
                ("200 OK", manifest(&["1.0.2"])),
                ("200 OK", truncated.into_bytes()),
            ]);
            assert!(result.is_err());
            assert_eq!(requests.len(), 2);
        }

        #[test]
        fn a_missing_published_manifest_deletes_nothing() {
            let (result, requests) = run(vec![("404 Not Found", vec![])]);
            assert_eq!(
                result.unwrap_err().to_string(),
                "公開済みの一覧が見つかりません"
            );
            assert_eq!(requests.len(), 1);
        }

        #[test]
        fn nothing_to_delete_sends_no_delete() {
            let (result, requests) = run(vec![
                ("200 OK", manifest(&["1.0.2"])),
                ("200 OK", listing_xml(&["1.0.1", "1.0.2"])),
            ]);
            assert_eq!(result.unwrap(), 0);
            assert_eq!(requests.len(), 2);
        }
    }
}
