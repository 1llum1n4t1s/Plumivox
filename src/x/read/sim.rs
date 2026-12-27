//! 一覧の続き読みの乱数試験。模擬の一覧を応答と画面の窓にして、`Run` の入出力の判定と `page_json`・cursor を通し、
//! `nextCursor` が無くなるまで読んで、重複・抜け・順の崩れを数える。

use std::collections::{HashMap, HashSet};

use super::*;

struct Rng(u64);

impl Rng {
    fn new(seed: u64) -> Self {
        let mut rng = Rng(0x9E37_79B9_7F4A_7C15 ^ (seed + 1).wrapping_mul(0xD134_2543_DE82_EF95));
        for _ in 0..5 {
            rng.below(2);
        }
        rng
    }

    fn below(&mut self, k: usize) -> usize {
        self.0 ^= self.0 << 13;
        self.0 ^= self.0 >> 7;
        self.0 ^= self.0 << 17;
        (self.0 % k as u64) as usize
    }

    fn one_in(&mut self, k: usize) -> bool {
        self.below(k) == 0
    }
}

/// 読み方の経路
///
/// `switch` は途中のページの本文を読めず、`mixed` は続きを読むたびに他の3つのどれかになる
const PATHS: [&str; 4] = ["responses", "screens", "switch", "mixed"];
/// 読む間の出来事
const EVENTS: [&str; 6] = ["none", "new", "delete", "reply", "pin", "all"];

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
enum Kind {
    Plain,
    Reposts,
    Cuts,
    Ads,
    Search,
    /// 返信の組の親が、本来の位置や別の組にも出る
    Twice,
    /// 同じ投稿を何人もがリポストし、元の投稿も一覧に出る
    Shared,
}

/// 秒 `n` の投稿の ID（Snowflake の形。検索の期間の絞り込みに使う）
fn id_at(second: u64) -> u64 {
    (second * 1000) << 22
}

#[derive(Clone)]
enum Entry {
    /// 会話の組（古い順）
    Talk(Vec<u64>),
    /// リポスト（自分の ID と元の投稿の ID）
    Repost { id: u64, original: u64 },
}

impl Entry {
    fn order(&self) -> u64 {
        match self {
            Entry::Talk(ids) => ids.iter().copied().max().unwrap_or(0),
            Entry::Repost { id, .. } => *id,
        }
    }

    /// 項目の中の投稿自身の ID
    fn keys(&self) -> Vec<u64> {
        match self {
            Entry::Talk(ids) => ids.clone(),
            Entry::Repost { id, .. } => vec![*id],
        }
    }
}

struct World {
    list: Vec<Entry>,
    pin: Option<u64>,
    /// 固定した投稿が、本来の位置にも出る
    pin_twice: bool,
    now: u64,
    old: u64,
}

impl World {
    fn new(rng: &mut Rng, kind: Kind) -> Self {
        let total = 6 + if rng.one_in(3) {
            rng.below(165)
        } else {
            rng.below(40)
        };
        let reposts = matches!(kind, Kind::Reposts | Kind::Cuts | Kind::Ads | Kind::Shared);
        let mut seconds: Vec<u64> = (0..total as u64).map(|i| 10_000 + i * 2).collect();
        // 会話の親子が離れた時刻になるように、近くで入れ替える
        for i in (1..seconds.len()).rev() {
            let j = rng.below(i + 1);
            if i - j < 5 {
                seconds.swap(i, j);
            }
        }
        let mut list = Vec::new();
        let mut at = 0;
        while at < seconds.len() {
            let second = seconds[at];
            if reposts && rng.one_in(if kind == Kind::Shared { 3 } else { 5 }) {
                let id = id_at(second);
                let mut original = id_at(100 + at as u64);
                if kind == Kind::Shared && !list.is_empty() && !rng.one_in(3) {
                    // 近くの項目の投稿か、そのリポストの元の投稿
                    let near = list.len() - 1 - rng.below(list.len().min(12));
                    let other = match &list[near] {
                        Entry::Talk(ids) => ids[rng.below(ids.len())],
                        Entry::Repost { original, .. } => *original,
                    };
                    if other < id {
                        original = other;
                    }
                }
                list.push(Entry::Repost { id, original });
                at += 1;
                continue;
            }
            let size = if kind == Kind::Search {
                1
            } else {
                [1, 1, 1, 2, 3, 3][rng.below(6)]
            };
            let end = (at + size).min(seconds.len());
            let mut ids: Vec<u64> = seconds[at..end].iter().map(|s| id_at(*s)).collect();
            if kind == Kind::Twice && at > 8 && rng.one_in(3) {
                // 前に作った（古い）単独の投稿か組の親への返信
                let old = rng.below(list.len());
                // 返信は親より新しい
                if let Entry::Talk(older) = &list[old]
                    && ids.iter().all(|id| older[0] < *id)
                {
                    ids.push(older[0]);
                }
            }
            ids.sort_unstable();
            list.push(Entry::Talk(ids));
            at = end;
        }
        let mut world = World {
            list,
            pin: None,
            pin_twice: rng.one_in(2),
            now: 20_000 + total as u64 * 2,
            old: 50,
        };
        world.sort();
        if kind != Kind::Search && rng.one_in(2) {
            world.repin(rng);
        }
        world
    }

    fn sort(&mut self) {
        self.list.retain(|e| !e.keys().is_empty());
        self.list.sort_by_key(|e| std::cmp::Reverse(e.order()));
    }

    fn repin(&mut self, rng: &mut Rng) {
        let ids: Vec<u64> = self
            .list
            .iter()
            .filter_map(|e| match e {
                Entry::Talk(ids) if ids.len() == 1 => Some(ids[0]),
                _ => None,
            })
            .collect();
        self.pin = (!ids.is_empty()).then(|| ids[rng.below(ids.len())]);
    }

    fn next_second(&mut self) -> u64 {
        self.now += 2;
        self.now
    }

    fn event(&mut self, rng: &mut Rng, kind: Kind, event: usize, moved: &mut HashSet<u64>) {
        let all = EVENTS[event] == "all";
        if all || EVENTS[event] == "new" {
            for _ in 0..rng.below(3) {
                let second = self.next_second();
                self.list.push(Entry::Talk(vec![id_at(second)]));
            }
        }
        if (all || EVENTS[event] == "delete") && !self.list.is_empty() {
            for _ in 0..1 + rng.below(2) {
                if self.list.is_empty() {
                    break;
                }
                let e = rng.below(self.list.len());
                match &mut self.list[e] {
                    Entry::Talk(ids) if !ids.is_empty() => {
                        // 消えた投稿は、一覧のどこにも出なくなる
                        let gone = ids.remove(rng.below(ids.len()));
                        self.list.retain_mut(|entry| match entry {
                            Entry::Talk(ids) => {
                                ids.retain(|id| *id != gone);
                                true
                            }
                            Entry::Repost { original, .. } => *original != gone,
                        });
                    }
                    Entry::Talk(_) => {}
                    Entry::Repost { .. } => {
                        self.list.remove(e);
                    }
                }
                self.sort();
            }
        }
        if (all || EVENTS[event] == "reply") && !self.list.is_empty() && kind != Kind::Search {
            let e = rng.below(self.list.len());
            let second = self.next_second();
            if let Entry::Talk(ids) = &mut self.list[e] {
                moved.extend(ids.iter().copied());
                ids.push(id_at(second));
            }
        }
        if (all || EVENTS[event] == "pin") && kind != Kind::Search {
            if rng.one_in(3) {
                self.pin = None;
            } else {
                self.repin(rng);
            }
        }
        self.sort();
        if let Some(pin) = self.pin
            && !self.list.iter().any(|e| e.keys().contains(&pin))
        {
            self.pin = None;
        }
    }
}

/// 一覧の 1 件。応答と画面での見え方
#[derive(Clone)]
struct Shown {
    /// 応答に出る投稿（広告は出ない）
    response: Option<Post>,
    screen: Post,
}

fn talk_post(id: u64, order: u64) -> Shown {
    let post = Post {
        id: id.to_string(),
        order: Order::Group(order.to_string()),
        ..Post::default()
    };
    Shown {
        screen: Post {
            order: Order::Own,
            ..post.clone()
        },
        response: Some(post),
    }
}

/// 読む一覧を、項目ごとに分けたページにする
fn pages(rng: &mut Rng, world: &mut World, kind: Kind, until: Option<i64>) -> Vec<Vec<Shown>> {
    let mut pages: Vec<Vec<Shown>> = Vec::new();
    let mut page: Vec<Shown> = Vec::new();
    if let Some(pin) = world.pin {
        let mut shown = talk_post(pin, pin);
        if let Some(post) = &mut shown.response {
            post.pinned = true;
        }
        // 固定の見出しは、画面でも分かることがある
        if (pin >> 22) / 2000 % 2 == 0 {
            shown.screen.pinned = true;
            shown.screen.order = Order::Unknown;
        }
        page.push(shown);
    }
    let size = 3 + rng.below(8);
    let mut entries = 0;
    for entry in &world.list {
        let second = (entry.order() >> 22) / 1000 + 1_288_834_974;
        if until.is_some_and(|u| second as i64 >= u) {
            continue;
        }
        match entry {
            Entry::Talk(ids) => {
                for id in ids {
                    if world.pin == Some(*id) && !world.pin_twice {
                        continue;
                    }
                    page.push(talk_post(*id, entry.order()));
                }
            }
            Entry::Repost { id, original } => page.push(Shown {
                response: Some(Post {
                    id: id.to_string(),
                    original: Some(original.to_string()),
                    order: Order::Group(id.to_string()),
                    ..Post::default()
                }),
                screen: Post {
                    id: original.to_string(),
                    order: Order::Unknown,
                    ..Post::default()
                },
            }),
        }
        if kind == Kind::Ads && rng.one_in(8) {
            world.old += 1;
            page.push(Shown {
                response: None,
                screen: Post {
                    id: id_at(world.old).to_string(),
                    ..Post::default()
                },
            });
        }
        entries += 1;
        if entries == size {
            pages.push(std::mem::take(&mut page));
            entries = 0;
        }
    }
    if !page.is_empty() {
        pages.push(page);
    }
    pages
}

/// 一覧を 1 回読む。`read.rs` の入出力の順に、`Run` の判定を呼ぶ
fn read_once(rng: &mut Rng, pages: &[Vec<Shown>], path: &str, kind: Kind, run: &mut Run) {
    let turn = match path {
        "screens" => 0,
        "switch" => rng.below(pages.len().max(1)),
        _ => usize::MAX,
    };
    // 期限で打ち切るまでのページの数
    let mut budget = if kind == Kind::Cuts {
        1 + rng.below(60)
    } else {
        usize::MAX
    };
    for (p, page) in pages.iter().enumerate() {
        if p == turn {
            run.lose_responses();
            if run.dom {
                // 画面を送った後と、続きを読む回は、画面を使わない。2 ページ目は、送る前に届くこともある
                let top = run.cursor.is_none() && (p == 0 || p == 1 && rng.one_in(2));
                let shown = pages.iter().flatten().map(|s| s.screen.clone());
                let height = if top { 1 + rng.below(8) } else { 0 };
                run.take_screen(shown.take(height).collect(), 0);
            }
            return;
        }
        if budget == 0 {
            run.cut = true;
            return;
        }
        budget -= 1;
        let next: Vec<Post> = page.iter().filter_map(|s| s.response.clone()).collect();
        let ads = page.len() - next.len();
        run.take_page(next, ads);
        if run.full {
            return;
        }
    }
    run.reached_end = true;
}

#[derive(Default, Debug)]
struct Tally {
    cases: u64,
    /// 同じ投稿を 2 度返した数
    duplicates: u64,
    /// 同じリポストを、自分の ID と元の投稿の ID の両方で返した数
    twice_reposted: u64,
    /// 末尾まで読めた件で返らなかった投稿の数と、その件数
    missed: u64,
    missed_cases: u64,
    /// そのうち、返信で上へ動いた組の投稿
    missed_moved: u64,
    disordered: u64,
    /// 明示の停止（末尾と言わず、続きの cursor も無い）
    stopped: u64,
    endless: u64,
    no_cursor: u64,
    longest_cursor: usize,
    failures: Vec<u64>,
}

fn run_case(seed: u64, path: usize, event: usize, kind: Kind, tally: &mut Tally) {
    let mut rng = Rng::new(seed);
    let mut world = World::new(&mut rng, kind);
    let host = BrowserHost::new(None);
    let cancel = CancelSignal::never();
    let kept = std::sync::Mutex::new(None);
    let ctx = ReadContext {
        host: &host,
        cancel: &cancel,
        account: "main",
        user_name: "Alice",
        verify_account: None,
        kept: &kept,
    };
    let binding = Binding {
        tool: if kind == Kind::Search {
            TOOL_SEARCH
        } else {
            TOOL_PROFILE
        },
        account: "main",
        user_name: "Alice",
        conditions: "h",
    };

    // 最初にあった投稿（見分け -> 一覧の中の順）。固定投稿は先頭
    let mut original: Vec<u64> = world.pin.into_iter().collect();
    for key in world.list.iter().flat_map(Entry::keys) {
        if !original.contains(&key) {
            original.push(key);
        }
    }
    // これまでに一覧にあった投稿（自分の ID -> 元の投稿の ID。リポストでなければ自分の ID）
    let mut listed: HashMap<u64, u64> = HashMap::new();
    let note = |listed: &mut HashMap<u64, u64>, world: &World| {
        for entry in &world.list {
            match entry {
                Entry::Talk(ids) => listed.extend(ids.iter().map(|id| (*id, *id))),
                Entry::Repost { id, original } => {
                    listed.insert(*id, *original);
                }
            }
        }
    };
    note(&mut listed, &world);
    let mut screens = false;

    let big = rng.one_in(4);
    let mut cursor: Option<String> = None;
    // 返した ID と、画面から読んだか
    let mut got: Vec<(u64, bool)> = Vec::new();
    let mut moved = HashSet::new();
    let (mut ended, mut failed, mut retry) = (false, false, false);
    tally.cases += 1;
    for round in 0.. {
        if round == 600 {
            tally.endless += 1;
            failed = true;
            break;
        }
        let limit = if big {
            50
        } else {
            1 + rng.below(if round % 3 == 0 { 50 } else { 8 })
        };
        let boundary = cursor
            .as_deref()
            .map(|c| cursor::decode(c, &binding).unwrap());
        let until = boundary
            .as_ref()
            .filter(|b| kind == Kind::Search && b.pinned != Some(true))
            .map(|b| b.time + 1);
        let pages = pages(&mut rng, &mut world, kind, until);
        let mut run = Run::new(limit, boundary);
        let way = match PATHS[path] {
            _ if retry => "responses",
            "mixed" => PATHS[rng.below(3)],
            way => way,
        };
        read_once(&mut rng, &pages, way, kind, &mut run);
        let run_dom = run.dom;
        let lost = run_dom || run.cut;
        let out = run.finish();
        let ids: Vec<u64> = out.posts.iter().map(|p| p.id.parse().unwrap()).collect();
        let response = page_json(&ctx, &out, limit, &binding);
        screens |= run_dom;
        got.extend(ids.into_iter().map(|id| (id, out.dom)));
        // 本文を読めずに 1 件も返せなかった回は、同じ cursor でもう一度読む
        if lost && !retry && out.posts.is_empty() {
            retry = true;
            continue;
        }
        retry = false;
        if response["hasNextPage"] == false {
            ended = response["coverage"]["stoppedBy"] != "timeout";
            break;
        }
        let Some(next) = response["nextCursor"].as_str() else {
            if response["coverage"]["tweetContinuationUnavailableReason"] == "cursor_unavailable" {
                tally.no_cursor += 1;
                failed = true;
            }
            break;
        };
        tally.longest_cursor = tally.longest_cursor.max(next.len());
        cursor = Some(next.to_string());
        world.event(&mut rng, kind, event, &mut moved);
        note(&mut listed, &world);
    }

    // 画面のリポストは元の投稿の ID なので、同じ ID は、画面でその ID に見える項目の数まで返ってよい
    let content = |id: &u64| listed.get(id).copied().unwrap_or(*id);
    let mut places: HashMap<u64, u64> = HashMap::new();
    for original in listed.values() {
        *places.entry(*original).or_default() += 1;
    }
    let (mut by_id, mut by_content) = (HashMap::new(), HashMap::new());
    for (id, _) in &got {
        *by_id.entry(*id).or_insert(0u64) += 1;
        *by_content.entry(content(id)).or_insert(0u64) += 1;
    }
    let most = |id: &u64| {
        if content(id) == *id {
            places.get(id).copied().unwrap_or(1)
        } else {
            1
        }
    };
    let repeated: u64 = by_id.iter().map(|(id, n)| n.saturating_sub(most(id))).sum();
    let beyond: u64 = by_content
        .iter()
        .map(|(o, n)| n.saturating_sub(places.get(o).copied().unwrap_or(1)))
        .sum();
    tally.duplicates += repeated;
    tally.twice_reposted += beyond.saturating_sub(repeated);
    failed |= repeated + beyond > 0;
    if !ended {
        tally.stopped += 1;
    } else {
        let alive: HashSet<u64> = world.list.iter().flat_map(Entry::keys).collect();
        let missed: Vec<u64> = original
            .iter()
            .copied()
            .filter(|k| {
                // 応答だけで読んだなら自分の ID、画面からも読んだなら、同じ内容が返っていればよい
                alive.contains(k)
                    && !by_id.contains_key(k)
                    && !(screens && by_content.contains_key(&content(k)))
            })
            .collect();
        if !missed.is_empty() {
            tally.missed += missed.len() as u64;
            tally.missed_cases += 1;
            tally.missed_moved += missed.iter().filter(|k| moved.contains(k)).count() as u64;
            failed = true;
        }
    }
    if EVENTS[event] == "none" {
        // 出来事が無ければ、元の一覧の順に返る（固定投稿の位置は問わない）
        let mut last = 0;
        for (n, (id, dom)) in got.iter().enumerate() {
            if Some(*id) == world.pin {
                continue;
            }
            // 画面から返した投稿の、元の投稿かリポストか見分けられなかった方は、続きで後から返ってよい
            if !dom && content(id) != *id && got[..n].contains(&(content(id), true)) {
                continue;
            }
            // 画面では、同じ元の投稿のどの項目かは分からないので、順に合うものがあればよい
            let places = || {
                (0..original.len())
                    .filter(|&k| original[k] == *id || *dom && content(&original[k]) == *id)
            };
            let at = places()
                .find(|at| *at >= last)
                .or_else(|| places().next_back())
                .unwrap_or(last);
            if at < last {
                tally.disordered += 1;
                failed = true;
                break;
            }
            last = at;
        }
    }
    if failed && tally.failures.len() < 5 {
        tally.failures.push(seed);
    }
}

fn run_kind(kind: Kind, per_condition: u64) -> Vec<(String, Tally)> {
    let mut out = Vec::new();
    for (path, name) in PATHS.iter().enumerate() {
        for (event, event_name) in EVENTS.iter().enumerate() {
            let mut tally = Tally::default();
            for case in 0..per_condition {
                let seed = case * 977 + (path * 7 + event) as u64 * 1_000_003;
                run_case(seed, path, event, kind, &mut tally);
            }
            out.push((format!("{kind:?} {name} {event_name}"), tally));
        }
    }
    out
}

/// 広告の混ざらない一覧では、重複・抜け・順の崩れが無く、必ず終わり、cursor が作れる
fn check(kind: Kind, per_condition: u64) {
    for (name, t) in run_kind(kind, per_condition) {
        assert_eq!(
            (t.duplicates, t.missed, t.disordered, t.endless, t.no_cursor),
            (0, 0, 0, 0, 0),
            "{name}: {t:?}"
        );
        // 途中で切られる条件のほかは、必ず末尾まで読み切る（止まった回は抜けを数えないので、別に確かめる）
        if !matches!(kind, Kind::Cuts) {
            assert_eq!(t.stopped, 0, "{name}: {t:?}");
        }
        assert!(t.longest_cursor <= 4096);
    }
}

#[test]
fn lists_without_reposts_lose_and_repeat_nothing() {
    check(Kind::Plain, 12);
}

#[test]
fn lists_with_reposts_lose_and_repeat_nothing() {
    check(Kind::Reposts, 12);
}

#[test]
fn lists_with_a_post_in_two_places_lose_and_repeat_nothing() {
    check(Kind::Twice, 12);
}

#[test]
fn lists_with_reposts_of_the_same_post_lose_nothing() {
    check(Kind::Shared, 12);
}

#[test]
fn reads_cut_in_the_middle_lose_nothing() {
    check(Kind::Cuts, 8);
}

#[test]
fn search_continuations_lose_and_repeat_nothing() {
    check(Kind::Search, 12);
}

#[test]
fn lists_with_ads_end_and_make_cursors() {
    for (name, t) in run_kind(Kind::Ads, 6) {
        assert_eq!((t.endless, t.no_cursor), (0, 0), "{name}: {t:?}");
    }
}

/// 大きい版で見つかった抜け・重複の例
#[test]
fn found_cases_stay_fixed() {
    for (kind, path, event, seed) in [
        // 固定されたばかりの投稿が、画面の先頭だけに出る
        (Kind::Plain, "screens", "pin", 11_001_987),
        // 返信で上へ動いた組の、先頭に見える親
        (Kind::Plain, "screens", "reply", 10_022_501),
        // 位置の並び順と同じ ID の投稿が固定された
        (Kind::Plain, "responses", "all", 5_017_601),
        // 位置と同じ並び順の組の親が、画面の先頭に見える
        (Kind::Cuts, "screens", "all", 15_375_571),
        // 元の投稿とそのリポストを返した後の、別の人の同じリポスト
        (Kind::Shared, "responses", "none", 16_609),
        // 位置の近くの、同じ元の投稿のリポストの間
        (Kind::Shared, "screens", "none", 7_001_975),
    ] {
        let index = |names: &[&str], name| names.iter().position(|n| *n == name).unwrap();
        let mut tally = Tally::default();
        run_case(
            seed,
            index(&PATHS, path),
            index(&EVENTS, event),
            kind,
            &mut tally,
        );
        assert_eq!(
            tally.failures, [0u64; 0],
            "{kind:?} {path} {event}: {tally:?}"
        );
    }
}

/// 大きい版。`cargo test --release --lib sim::large -- --ignored --nocapture`
#[test]
#[ignore = "takes minutes"]
fn large() {
    let count = std::env::var("PLUMIVOX_SIM_CASES")
        .ok()
        .and_then(|v| v.parse().ok())
        .unwrap_or(3000);
    for kind in [
        Kind::Plain,
        Kind::Reposts,
        Kind::Cuts,
        Kind::Ads,
        Kind::Search,
        Kind::Twice,
        Kind::Shared,
    ] {
        let results = run_kind(kind, count);
        let mut total = Tally::default();
        for (name, t) in &results {
            println!("{name}: {t:?}");
            total.cases += t.cases;
            total.duplicates += t.duplicates;
            total.twice_reposted += t.twice_reposted;
            total.missed += t.missed;
            total.missed_cases += t.missed_cases;
            total.missed_moved += t.missed_moved;
            total.disordered += t.disordered;
            total.stopped += t.stopped;
            total.endless += t.endless;
            total.no_cursor += t.no_cursor;
            total.longest_cursor = total.longest_cursor.max(t.longest_cursor);
        }
        println!("TOTAL {kind:?}: {total:?}");
    }
}
