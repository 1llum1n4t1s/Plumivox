//! 一覧の続き読み（純粋関数だけ。通信もブラウザも使わない）。
//!
//! 投稿は判定せずに並びへ足していき（[`Tape`]）、返すものは並び全体から毎回計算し直す（[`plan`]）。固定投稿か、
//! 会話の組の並び順はいくつか、続きに届いたかは後の投稿を見ないと決まらないので、1件ごとに決めて後で取り消すことは
//! しない。並び順は投稿の ID の大小（[`compare_ids`]）で、一覧は項目（会話の組）の中の最大の ID の降順に並ぶ。

use std::cmp::Ordering;
use std::collections::HashSet;
use std::sync::Arc;

use crate::x::cursor::{Boundary, MAX_EARLIER, MAX_PINS, MAX_REPOSTS};
use crate::x::timeline::{Order, Post, compare_ids, parse_created_at};

/// 画面の組の並び順を確かとするのに要る、後ろの閉じた組の数
const NEXT: usize = 2;

/// 並びの1件
#[derive(Debug, Clone)]
pub struct Item {
    id: String,
    /// リポストの元の投稿の ID（画面のリポストらしい投稿は自分の ID）
    orig: Option<String>,
    /// 応答の項目の中の最大の ID（画面から読んだものは `None`）
    key: Option<String>,
    /// 並び順を ID で決められる（画面のリポストらしい投稿だけ false）
    ordered: bool,
    /// 応答で先頭固定と分かる
    pinned: bool,
    pub post: Arc<Post>,
}

impl Item {
    /// 応答の投稿
    pub fn response(post: Post) -> Self {
        let key = match &post.order {
            Order::Group(key) => key.clone(),
            Order::Own | Order::Unknown => post.id.clone(),
        };
        Item {
            id: post.id.clone(),
            orig: post.original.clone(),
            key: Some(key),
            ordered: true,
            pinned: post.pinned,
            post: Arc::new(post),
        }
    }

    /// 画面から読んだ投稿
    pub fn screen(post: Post) -> Self {
        let ordered = post.order != Order::Unknown;
        Item {
            id: post.id.clone(),
            orig: (!ordered).then(|| post.id.clone()),
            key: None,
            ordered,
            pinned: false,
            post: Arc::new(post),
        }
    }
}

fn lt(a: &str, b: &str) -> bool {
    compare_ids(a, b) == Ordering::Less
}

/// 投稿の時刻（日時が無ければ ID（Snowflake）から）
fn post_time(post: &Post) -> i64 {
    post.created_at
        .as_deref()
        .and_then(parse_created_at)
        .or_else(|| {
            let id: u64 = post.id.parse().ok()?;
            i64::try_from((id >> 22).checked_add(1_288_834_974_657)? / 1000).ok()
        })
        .unwrap_or(0)
}

/// 並びの各項目の並び順
struct Ranks {
    /// 項目（組）の並び順（組の中の最大の ID）。決められないものは `None`
    raw: Vec<Option<String>>,
    /// 先頭固定の投稿
    pin: Vec<bool>,
    /// 並び順が確か（後ろを読んでも変わらない）
    sure: Vec<bool>,
    /// 位置にしてよい（画面の最後の組は、まだ大きい ID が続きうる）
    firm: Vec<bool>,
}

/// 並び全体から並び順を決める。画面の投稿の数のおよそ2乗の計算量。
///
/// 画面の組は隣り合って ID が増える間、応答の組は同じ項目の連なり。組の切り方は、並び順が上がらず、余る投稿
/// （広告など）が最も少ないものを選び、余ったものは並び順なしにする
fn rank(v: &[Item], finished: bool) -> Ranks {
    let n = v.len();
    let mut pin: Vec<bool> = v.iter().map(|i| i.pinned).collect();
    let mut usable: Vec<bool> = v.iter().map(|i| i.ordered && !i.pinned).collect();
    let (mut sure, mut firm) = (vec![true; n], vec![true; n]);
    let mut raw: Vec<Option<String>> = vec![None; n];
    // 先頭の1件だけの項目は固定投稿かもしれないので、後で決める
    let first = n > 0 && usable[0] && v[0].key.as_ref().is_none_or(|k| *k == v[0].id);
    if first {
        usable[0] = false;
    }
    let own = |i: usize| v[i].key.as_deref().unwrap_or(&v[i].id);

    // 組の候補（始め, 終わり, 重み）。画面の組はどこで切れてもよい
    let mut segments: Vec<(usize, usize, usize)> = Vec::new();
    for i in 0..n {
        if !usable[i] {
            continue;
        }
        let grouped = v[i].key.is_some();
        let mut weight = 0;
        for j in i..n {
            if !usable[j] || v[j].key.is_some() != grouped {
                break;
            }
            let apart = if grouped {
                v[j].key != v[i].key
            } else {
                j > i && !lt(&v[j - 1].id, &v[j].id)
            };
            if j > i && apart {
                break;
            }
            weight += 1;
            segments.push((i, j, weight));
        }
    }

    // 並び順が上がらない選び方で重みが最大のもの。同点は並び順の大きい方
    let mut best: Vec<(usize, Option<usize>)> = vec![(0, None); segments.len()];
    for a in (0..segments.len()).rev() {
        let mut found: (usize, Option<usize>) = (0, None);
        let end = segments[a].1;
        for t in a + 1..segments.len() {
            if segments[t].0 > end
                && !lt(own(end), own(segments[t].1))
                && (best[t].0 > found.0
                    || best[t].0 == found.0
                        && found
                            .1
                            .is_some_and(|p| lt(own(segments[p].1), own(segments[t].1))))
            {
                found = (best[t].0, Some(t));
            }
        }
        best[a] = (found.0 + segments[a].2, found.1);
    }
    let mut at = (0..segments.len()).max_by(|&x, &y| {
        best[x]
            .0
            .cmp(&best[y].0)
            .then_with(|| compare_ids(own(segments[x].1), own(segments[y].1)))
    });
    let mut kept = Vec::new();
    while let Some(a) = at {
        kept.push(a);
        at = best[a].1;
    }

    // 組が閉じた = 次が見えていて、組の続きではない
    let closed = |a: usize| {
        let (start, j, _) = segments[a];
        v[start].key.is_some()
            || j + 1 < n && !(usable[j + 1] && v[j + 1].key.is_none() && lt(&v[j].id, &v[j + 1].id))
    };
    let mut limit = if finished { n } else { 0 };
    for (x, &a) in kept.iter().enumerate() {
        let (i, j, _) = segments[a];
        let settled = finished
            || v[i].key.is_some()
            || (closed(a) && kept.get(x + NEXT).is_some_and(|&b| closed(b)));
        for q in i..=j {
            raw[q] = Some(own(j).to_string());
            sure[q] = settled;
            firm[q] = v[i].key.is_some() || kept.get(x + 1).is_some();
        }
        if settled {
            limit = j + 1;
        }
    }
    for i in 0..n {
        if raw[i].is_none() && v[i].ordered && !pin[i] {
            sure[i] = i < limit;
        }
    }

    // 先頭の1件は、次の項目の並び順と比べる
    if first {
        // 画面のリポストの並び順は分からないので、リポストの前の1件は固定投稿かもしれず、位置にしない
        if v[0].key.is_none() && v.get(1).is_some_and(|i| !i.ordered) {
            firm[0] = false;
        }
        let id = &v[0].id;
        match (1..n).find(|&j| raw[j].is_some()) {
            None => {
                sure[0] = finished;
                raw[0] = Some(id.clone());
            }
            Some(j) => {
                let next = raw[j].clone().unwrap_or_default();
                let again = v[1..].iter().any(|i| i.ordered && i.id == *id);
                if lt(id, &next) || *id == next {
                    pin[0] = true;
                } else if again && sure[j] {
                    // 本来の位置がもう一度出ているので、先頭の方を本来の位置にする
                    for k in 1..n {
                        if v[k].id == *id {
                            raw[k] = None;
                        }
                    }
                    raw[0] = Some(id.clone());
                } else {
                    sure[0] = sure[j];
                    raw[0] = Some(id.clone());
                }
            }
        }
    }
    Ranks {
        raw,
        pin,
        sure,
        firm,
    }
}

/// 読んだ順の並び。応答だけ、または画面だけから作る（両方の投稿は1つの並びへつながない）
#[derive(Default)]
pub struct Tape {
    items: Vec<Item>,
}

impl Tape {
    /// 読んだ投稿を足す
    pub fn add(&mut self, next: Vec<Item>) {
        self.items.extend(next);
    }

    /// 持っている件数
    pub fn count(&self) -> usize {
        self.items.len()
    }

    /// 今の並び
    pub fn view(&self) -> &[Item] {
        &self.items
    }
}

/// [`plan`] の結果
pub struct Plan {
    /// 返す投稿の、並びの中の位置（返す順）
    pub posts: Vec<usize>,
    /// 確かな投稿だけで件数の上限に達した
    pub full: bool,
    /// 上限を超える確かな投稿がある
    pub overflow: bool,
    /// 受け取った cursor の位置を過ぎた
    pub passed: bool,
    /// 次の cursor（返す投稿が無ければ `None`）
    pub next: Option<Boundary>,
}

/// 並び `v` から、cursor `cur` の続きとして返す投稿と次の cursor を決める。`finished` は一覧の末尾まで読んだ、
/// `stop` はこれ以上読まない（位置を過ぎていれば未確定分も返す）
pub fn plan(v: &[Item], cur: Option<&Boundary>, limit: usize, finished: bool, stop: bool) -> Plan {
    // 固定投稿だけを返した cursor は、位置がまだ先頭
    let at = cur.filter(|c| c.pinned != Some(true));
    let k = rank(v, finished);
    let mut known: HashSet<&str> = HashSet::new();
    if let Some(c) = cur {
        known.insert(&c.oldest_id);
        known.extend(
            c.earlier
                .iter()
                .chain(&c.reposts)
                .chain(&c.pins)
                .map(String::as_str),
        );
    }
    let base = at.map(|c| {
        c.order
            .as_deref()
            .filter(|k| lt(&c.oldest_id, k))
            .unwrap_or(&c.oldest_id)
    });

    // 元の並び順: 組の中の `top` より新しい ID を除いた最大（返信で上へ動いた組も、新しい投稿も1つの規則で扱う）
    let mut was: Vec<Option<String>> = vec![None; v.len()];
    let mut i = 0;
    while i < v.len() {
        let mut j = i + 1;
        if let Some(raw) = &k.raw[i] {
            while j < v.len() && k.raw[j] == k.raw[i] {
                j += 1;
            }
            let cap = at.and_then(|c| {
                c.top.as_deref().or_else(|| {
                    base.filter(|b| {
                        c.order.is_some()
                            && lt(b, raw)
                            && v[i..j].iter().any(|p| p.id == *b || p.id == c.oldest_id)
                    })
                })
            });
            let live = |p: &Item| cap.is_none_or(|c| !lt(c, &p.id));
            let max = v[i..j]
                .iter()
                .filter(|p| live(p))
                .map(|p| &p.id)
                .chain(Some(raw).filter(|r| cap.is_none_or(|c| !lt(c, r))))
                .max_by(|a, b| compare_ids(a, b));
            for x in i..j {
                if live(&v[x]) {
                    was[x] = max.cloned();
                }
            }
        }
        i = j;
    }

    // 位置の組が下がらず上へ動いていたら、その組の元の並び順まで位置を上げる
    // 同じ投稿が一覧の2か所に出るなら、並び順が位置と同じ方を選ぶ
    let mark = at.and_then(|c| {
        let hit = |i: &usize| was[*i].is_some() && v[*i].id == c.oldest_id;
        let all = 0..v.len();
        all.clone()
            .find(|i| hit(i) && was[*i].as_deref() == base)
            .or_else(|| all.clone().find(hit))
    });
    let edge: Option<String> = base.map(|b| {
        mark.filter(|_| at.is_some_and(|c| c.top.is_none()))
            .and_then(|m| was[m].as_deref())
            .filter(|w| lt(b, w))
            .unwrap_or(b)
            .to_string()
    });
    let edge = edge.as_deref();
    let front = (0..v.len())
        .rev()
        .find(|&i| k.raw[i].is_some() && k.sure[i])
        .and_then(|i| k.raw[i].as_deref());
    let passed = edge.is_none_or(|e| finished || front.is_some_and(|f| lt(f, e)));

    // 並び順の無い投稿（画面のリポストなど）は、前後の並び順と目印で決める
    let prev = |i: usize| (0..i).rev().find_map(|j| k.raw[j].as_deref());
    let next = |i: usize| {
        (i + 1..v.len())
            .find(|&j| k.raw[j].is_some())
            .filter(|&j| k.sure[j])
            .and_then(|j| k.raw[j].as_deref())
    };
    let over = |p: Option<&str>, e: &str| p.is_none_or(|p| !lt(p, e));
    let loose = |i: usize| {
        k.raw[i].is_none()
            && !k.pin[i]
            && !(i > 0 && v[i].ordered && v[i].id == v[0].id && k.raw[0].is_some())
    };
    // 返す候補（並び順, 位置, 確か）
    let mut found: Vec<(Option<&str>, usize, bool)> = Vec::new();
    let mut once: HashSet<&str> = HashSet::new();
    for i in 0..v.len() {
        let p = &v[i];
        if known.contains(p.id.as_str()) {
            continue;
        }
        if k.pin[i] {
            match edge {
                None => found.push((None, i, true)),
                // 位置と同じ ID でも、返した覚えが無ければまだ返していない
                Some(e) if !lt(e, &p.id) => found.push((Some(&p.id), i, true)),
                _ => {}
            }
        } else if let Some(w) = was[i].as_deref() {
            if let (Some(e), Some(c)) = (edge, at) {
                match compare_ids(w, e) {
                    Ordering::Greater => continue,
                    Ordering::Equal if !lt(&c.oldest_id, &p.id) && mark.is_none_or(|m| i < m) => {
                        continue;
                    }
                    _ => {}
                }
            }
            // 位置より後に画面から返したリポスト。1件返したら、応答でも1件だけを同じものとみなす。返したのが元の
            // 投稿の方だったかもしれなければ、除かない
            if let Some(o) = &p.orig
                && cur.is_some_and(|c| c.reposts.contains(o))
                && !v.iter().any(|q| q.id == *o && q.orig.is_none())
                && once.insert(o)
            {
                continue;
            }
            found.push((Some(w), i, k.sure[i]));
        } else if loose(i) {
            if let Some(e) = edge
                && over(prev(i), e)
            {
                match next(i) {
                    Some(x) if !lt(x, e) => continue,
                    None if !finished => continue,
                    _ => {}
                }
            } else if let Some(e) = edge
                && next(i).is_some_and(|x| !lt(x, e))
            {
                continue;
            }
            found.push((prev(i), i, k.sure[i]));
        }
    }
    // 固定投稿は、続きでは自分の ID の位置に置き、本来の位置があればそちらを先にする
    let place = |i: usize| {
        if k.pin[i] && edge.is_some() {
            usize::MAX
        } else {
            i
        }
    };
    found.sort_by(|a, b| {
        match (a.0, b.0) {
            (None, None) => Ordering::Equal,
            (None, _) => Ordering::Less,
            (_, None) => Ordering::Greater,
            (Some(x), Some(y)) => compare_ids(y, x),
        }
        .then(place(a.1).cmp(&place(b.1)))
    });
    let mut seen: HashSet<&str> = HashSet::new();
    found.retain(|f| seen.insert(&v[f.1].id));

    // 確かな所までだけ数える
    let split = found
        .iter()
        .position(|f| !(finished || f.2 && f.0.is_none_or(|o| front.is_some_and(|x| !lt(o, x)))))
        .unwrap_or(found.len());
    let (full, overflow) = (split >= limit, split > limit);
    let mut end = split.min(limit);
    if stop && !full && passed {
        end = found.len().min(limit);
    }
    let out = &found[..end];

    let next_cursor = (!out.is_empty()).then(|| {
        let mut c = Boundary::default();
        // 位置は、並び順の確かな投稿でだけ進める
        let pos = out[..split.min(end)]
            .iter()
            .rposition(|f| f.0.is_some() && (was[f.1].is_some() && k.firm[f.1] || k.pin[f.1]));
        if let Some(p) = pos {
            c.oldest_id = v[out[p].1].id.clone();
            c.time = post_time(&v[out[p].1].post);
            c.order = out[p].0.map(str::to_string);
            c.top = match at {
                Some(q) => q.top.clone(),
                None => k
                    .raw
                    .iter()
                    .flatten()
                    .max_by(|a, b| compare_ids(a, b))
                    .cloned(),
            };
            c.pinned = Some(false);
        } else if let Some(q) = at {
            c = Boundary {
                order: edge.map(str::to_string),
                earlier: Vec::new(),
                pins: Vec::new(),
                pinned: Some(false),
                ..q.clone()
            };
        } else {
            c.pinned = Some(true);
            c.oldest_id = v[out[end - 1].1].id.clone();
            c.time = post_time(&v[out[end - 1].1].post);
            if let Some(q) = cur {
                c.reposts = q.reposts.clone();
            }
        }
        let mut earlier: Vec<String> = known.iter().map(|s| s.to_string()).collect();
        for (j, f) in out.iter().enumerate() {
            let id = v[f.1].id.clone();
            if !k.pin[f.1] && (loose(f.1) || !k.firm[f.1]) && pos.is_none_or(|p| j > p) {
                c.reposts.push(id.clone());
            } else {
                earlier.push(id.clone());
            }
            if f.1 == 0 && (k.pin[0] || !v[0].ordered || !k.sure[0]) {
                c.pins.push(id);
            }
        }
        if let Some(q) = cur {
            c.pins.extend(q.pins.iter().cloned());
        }
        let (order, oldest, head) = (c.order.clone(), c.oldest_id.clone(), c.pinned == Some(true));
        let below = |i: &String| head || order.as_ref().is_none_or(|o| !lt(o, i)) && *i != oldest;
        c.pins.retain(&below);
        c.pins.dedup();
        c.pins.truncate(MAX_PINS);
        earlier
            .retain(|i| below(i) && *i != oldest && !c.reposts.contains(i) && !c.pins.contains(i));
        earlier.sort_by(|a, b| compare_ids(b, a));
        earlier.dedup();
        earlier.truncate(MAX_EARLIER);
        c.earlier = earlier;
        c.reposts
            .drain(..c.reposts.len().saturating_sub(MAX_REPOSTS));
        c
    });
    Plan {
        posts: out.iter().map(|f| f.1).collect(),
        full,
        overflow,
        passed,
        next: next_cursor,
    }
}

#[cfg(test)]
mod tests;
