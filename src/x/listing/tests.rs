use super::*;
use crate::x::cursor::{self, Binding};

fn post(id: &str) -> Post {
    Post {
        id: id.to_string(),
        ..Post::default()
    }
}

fn posts(ids: &[&str]) -> Vec<Post> {
    ids.iter().map(|i| post(i)).collect()
}

/// 組 `key` の投稿を並べる
fn group(key: &str, ids: &[&str]) -> Vec<Post> {
    let mut list = posts(ids);
    for post in &mut list {
        post.order = Order::Group(key.into());
    }
    list
}

/// 画面から読んだ、リポストらしい投稿
fn repost(id: &str) -> Post {
    Post {
        order: Order::Unknown,
        ..post(id)
    }
}

/// 元の投稿が `original` の、応答のリポスト
fn retweet(id: &str, original: &str) -> Post {
    Post {
        original: Some(original.into()),
        ..post(id)
    }
}

fn pinned(id: &str) -> Post {
    Post {
        pinned: true,
        ..post(id)
    }
}

fn until(id: &str, order: Option<&str>, earlier: &[&str]) -> Boundary {
    Boundary {
        oldest_id: id.into(),
        order: order.map(str::to_string),
        top: order.map(str::to_string),
        earlier: earlier.iter().map(|id| id.to_string()).collect(),
        pinned: Some(false),
        ..Boundary::default()
    }
}

fn after(id: &str) -> Option<Boundary> {
    Some(until(id, None, &[]))
}

/// 読んだ並びと、そこから返す投稿
struct Read {
    ids: Vec<String>,
    plan: Plan,
}

fn take(tape: &Tape, cur: Option<&Boundary>, limit: usize, finished: bool) -> Read {
    let view = tape.view();
    let plan = plan(view, cur, limit, finished, true);
    Read {
        ids: plan.posts.iter().map(|&i| view[i].id.clone()).collect(),
        plan,
    }
}

/// 応答のページを順に取り込む
fn responses(pages: &[Vec<Post>]) -> Tape {
    let mut tape = Tape::default();
    for page in pages {
        tape.add(page.iter().cloned().map(Item::response).collect());
    }
    tape
}

/// 画面から読んだ投稿の並び（見やすいように分けて書く）
fn screens(parts: &[Vec<Post>]) -> Tape {
    let mut tape = Tape::default();
    tape.add(parts.iter().flatten().cloned().map(Item::screen).collect());
    tape
}

fn read(list: Vec<Post>, cur: Option<Boundary>, limit: usize) -> Read {
    take(&responses(&[list]), cur.as_ref(), limit, false)
}

fn read_to_end(list: Vec<Post>, cur: Option<Boundary>) -> Read {
    take(&responses(&[list]), cur.as_ref(), 20, true)
}

/// 最初に見えている画面だけを読んで、そこで止める
fn first_screen(parts: &[Vec<Post>], limit: usize) -> Read {
    take(&screens(parts), None, limit, false)
}

#[test]
fn duplicates_in_one_batch_are_dropped() {
    assert_eq!(read(posts(&["5", "4", "4"]), None, 5).ids, ["5", "4"]);
}

#[test]
fn a_post_seen_in_an_earlier_batch_is_dropped() {
    let tape = responses(&[posts(&["5", "4"]), posts(&["3", "5"])]);
    assert_eq!(take(&tape, None, 5, false).ids, ["5", "4", "3"]);
}

#[test]
fn posts_beyond_the_limit_are_dropped_and_reported_as_overflow() {
    let r = read(posts(&["5", "4", "3"]), None, 2);
    assert_eq!(r.ids, ["5", "4"]);
    assert!(r.plan.overflow && r.plan.full);
}

#[test]
fn exactly_the_limit_is_not_an_overflow() {
    let r = read(posts(&["5", "4"]), None, 2);
    assert_eq!(r.ids, ["5", "4"]);
    assert!(!r.plan.overflow && r.plan.full);
}

#[test]
fn a_search_resume_drops_the_boundary_and_newer_posts() {
    let r = read(posts(&["101", "100", "99", "98"]), after("100"), 5);
    assert_eq!(r.ids, ["99", "98"]);
}

#[test]
fn a_search_resume_compares_ids_numerically() {
    // 文字列順では "99" > "100" になるが、99 は境界 100 より古い
    assert_eq!(read_to_end(posts(&["99"]), after("100")).ids, ["99"]);
}

#[test]
fn a_conversation_whose_newest_post_is_deleted_does_not_repeat_its_returned_posts() {
    // 組 [50, 60, 200] の 50・60 まで返した後に 200 が消えた。組の並び順は 60 に下がる
    for newer in [&["300"][..], &[]] {
        let mut list = posts(newer);
        list.extend(group("60", &["50", "60"]));
        list.extend(posts(&["40"]));
        let r = read(list, Some(until("60", Some("200"), &["50"])), 5);
        assert_eq!(r.ids, ["40"], "{newer:?}");
    }
}

#[test]
fn the_rest_of_a_conversation_is_returned_after_its_boundary_and_newest_posts_are_deleted() {
    // 組 [50, 60, 70, 200] の 60 まで返した後に、60 と 200 が消えた
    let mut list = posts(&["300"]);
    list.extend(group("70", &["50", "70"]));
    list.extend(posts(&["40"]));
    let first = read(list.clone(), Some(until("60", Some("200"), &["50"])), 1);
    assert_eq!(first.ids, ["70"]);
    // 続きの cursor は、前の回までに返した分も持つ
    assert_eq!(read(list, first.plan.next, 5).ids, ["40"]);
}

#[test]
fn a_moved_conversation_is_recognized_by_an_earlier_returned_post() {
    // 境界 60 と組の最新 200 が消え、新しい返信 400 が付いて上へ動いた
    let mut list = group("400", &["50", "70", "400"]);
    list.extend(posts(&["300", "40"]));
    let r = read(list, Some(until("60", Some("200"), &["50"])), 5);
    assert_eq!(r.ids, ["70", "40"]);
}

#[test]
fn a_pinned_returned_post_does_not_pass_the_boundary() {
    let mut list = group("50", &["50"]);
    list.extend(posts(&["300"]));
    list.extend(group("200", &["60", "200"]));
    let r = read(list, Some(until("60", Some("200"), &["50"])), 5);
    assert_eq!(r.ids, ["200"]);
}

#[test]
fn the_cursor_carries_the_returned_posts_at_or_below_the_position() {
    let mut list = posts(&["300"]);
    list.extend(group("200", &["50", "60", "200"]));
    let next = read(list, None, 3).plan.next.unwrap();
    assert_eq!(
        (next.oldest_id.as_str(), next.order.as_deref()),
        ("60", Some("200"))
    );
    assert_eq!(next.earlier, ["50"]);
}

#[test]
fn the_returned_posts_are_cut_to_the_newest_ones() {
    let all: Vec<String> = (100..180).map(|n| n.to_string()).collect();
    let list: Vec<&str> = all.iter().map(String::as_str).collect();
    let r = take(&responses(&[group("200", &list)]), None, 80, true);
    let earlier = r.plan.next.unwrap().earlier;
    assert_eq!(earlier.len(), MAX_EARLIER);
    assert_eq!(earlier[0], "178");
}

#[test]
fn a_shrunk_conversation_below_another_one_does_not_hide_that_one() {
    // 組 [110, 140, 160] を返し終えた後に 160 が消え、まだ返していない組 [130, 150] の下へ移った
    for (rest, expected) in [
        (&["100"][..], &["130", "150", "100"][..]),
        (&[], &["130", "150"]),
    ] {
        let mut list = group("150", &["130", "150"]);
        list.extend(group("140", &["110", "140"]));
        list.extend(posts(rest));
        let r = read(list, Some(until("160", Some("160"), &["110", "140"])), 5);
        assert_eq!(r.ids, expected);
    }
}

#[test]
fn a_single_older_post_above_the_shrunk_conversation_is_returned() {
    let mut list = posts(&["150"]);
    list.extend(group("140", &["110", "140"]));
    let r = read(list, Some(until("160", Some("160"), &["110", "140"])), 5);
    assert_eq!(r.ids, ["150"]);
}

#[test]
fn the_only_older_post_is_returned_at_the_end_of_the_list() {
    assert_eq!(read_to_end(posts(&["90"]), after("100")).ids, ["90"]);
}

#[test]
fn posts_of_an_earlier_conversation_are_not_returned_again_from_a_lower_place() {
    // 組 [50, 60, 200] と 150 を返した後に 200 が消え、組が 150 の下へ移った
    let mut list = group("200", &["50", "60", "200"]);
    list.extend(posts(&["150"]));
    let next = read_to_end(list, None).plan.next;
    let mut list = posts(&["300", "150", "100"]);
    list.extend(group("60", &["50", "60"]));
    list.extend(posts(&["40"]));
    assert_eq!(read(list, next, 5).ids, ["100", "40"]);
}

#[test]
fn a_whole_conversation_returned_from_the_screen_is_not_returned_again() {
    // 画面から読んだ組 [50, 60, 200] の後に 200 が消えた
    let next = first_screen(&[posts(&["50", "60", "200"])], 20).plan.next;
    let mut list = group("60", &["50", "60"]);
    list.extend(posts(&["40", "30"]));
    let r = read_to_end(list, next);
    assert_eq!(r.ids, ["40", "30"]);
}

#[test]
fn a_boundary_post_that_was_pinned_later_does_not_pass_the_boundary() {
    let list = vec![pinned("100"), post("300"), post("90")];
    assert_eq!(read(list, after("100"), 5).ids, ["90"]);
}

#[test]
fn a_first_post_older_than_the_next_one_is_a_pinned_post() {
    let list = posts(&["100", "300", "90"]);
    let first = read(list.clone(), None, 1);
    assert_eq!(first.ids, ["100"]);
    assert_eq!(read(list, first.plan.next, 5).ids, ["300", "90"]);
}

#[test]
fn a_post_pinned_between_two_reads_is_returned_at_its_own_place() {
    for known in [true, false] {
        let mut list = posts(&["80", "300", "100", "90", "80", "70"]);
        list[0].pinned = known;
        let r = read(list, after("100"), 5);
        assert_eq!(r.ids, ["90", "80", "70"], "{known}");
    }
}

#[test]
fn a_pinned_post_returned_first_is_not_returned_again_at_its_own_place() {
    let list = posts(&["100", "300", "200", "100", "90"]);
    let first = read(list.clone(), None, 2);
    assert_eq!(first.ids, ["100", "300"]);
    assert_eq!(read(list, first.plan.next, 5).ids, ["200", "90"]);
}

/// 画面から [300, 50] を返した cursor の続き。50 は組 [50, 200] の親
fn after_the_parent_from_the_screen(rest: &[&str]) -> Vec<String> {
    let windows = [
        posts(&["300"]),
        posts(&["50"]),
        posts(&["200", "180", "40"]),
    ];
    let first = first_screen(&windows, 2);
    assert_eq!(first.ids, ["300", "50"]);
    read_to_end(posts(rest), first.plan.next).ids
}

#[test]
fn a_deleted_boundary_from_the_screen_loses_nothing_after_its_conversation() {
    let got = after_the_parent_from_the_screen(&["300", "200", "180", "40"]);
    assert_eq!(got, ["200", "180", "40"]);
}

#[test]
fn a_boundary_from_the_screen_that_moved_down_does_not_hide_the_posts_above_it() {
    let got = after_the_parent_from_the_screen(&["300", "180", "50", "40"]);
    assert_eq!(got, ["180", "40"]);
}

#[test]
fn after_only_the_pinned_post_was_returned_the_whole_list_follows() {
    let list = vec![pinned("100"), post("300"), post("90")];
    let first = read(list.clone(), None, 1);
    let next = first.plan.next.clone().unwrap();
    assert_eq!(
        (first.ids, next.pinned),
        (vec!["100".to_string()], Some(true))
    );
    assert_eq!(read(list, Some(next), 5).ids, ["300", "90"]);
}

#[test]
fn a_boundary_resume_waits_while_only_newer_posts_arrive() {
    let r = read(posts(&["130", "120"]), after("100"), 5);
    assert!(r.ids.is_empty() && !r.plan.passed);
}

#[test]
fn a_boundary_resume_keeps_the_posts_after_the_boundary() {
    let tape = responses(&[posts(&["130", "120"]), posts(&["100", "90", "80"])]);
    let r = take(&tape, after("100").as_ref(), 5, false);
    assert_eq!(
        (r.ids, r.plan.passed),
        (vec!["90".into(), "80".into()], true)
    );
}

#[test]
fn a_boundary_resume_restarts_at_the_first_older_post_when_the_boundary_is_gone() {
    let r = read(posts(&["130", "95", "90"]), after("100"), 5);
    assert_eq!(r.ids, ["95", "90"]);
}

#[test]
fn a_pinned_old_post_at_the_top_is_not_taken_for_passing_the_boundary() {
    let tape = responses(&[posts(&["10", "130", "100", "90"])]);
    let view = tape.view();
    let reading = plan(view, after("100").as_ref(), 5, false, false);
    let ids: Vec<&str> = reading.posts.iter().map(|&i| view[i].id.as_str()).collect();
    assert_eq!(ids, ["90"]);
    // 読み終えるときは、まだ返していない固定投稿を、自分の ID の位置（境界より後）に返す
    assert_eq!(
        take(&tape, after("100").as_ref(), 5, false).ids,
        ["90", "10"]
    );
}

/// N300、会話の組 [P50（親）, R200（返信）]、A180、B170
fn with_conversation() -> Vec<Post> {
    let mut list = posts(&["300"]);
    list.extend(group("200", &["50", "200"]));
    list.extend(posts(&["180", "170"]));
    list
}

/// 組 [50, 200] に新しい返信 400 が付いて先頭へ動いた一覧
fn moved_conversation(rest: &[&str]) -> Vec<Post> {
    let mut list = group("400", &["50", "200", "400"]);
    list.extend(posts(rest));
    list
}

#[test]
fn a_moved_conversation_split_by_the_limit_continues_from_its_old_place() {
    let list = moved_conversation(&["300", "180"]);
    let first = read(list.clone(), Some(until("50", Some("200"), &[])), 1);
    assert_eq!(first.ids, ["200"]);
    assert_eq!(read(list, first.plan.next.clone(), 5).ids, ["180"]);
}

#[test]
fn a_moved_conversation_is_recognized_after_its_boundary_post_is_deleted() {
    let mut list = moved_conversation(&["300", "180"]);
    list.remove(0);
    let r = read(list, Some(until("50", Some("200"), &[])), 5);
    assert_eq!(r.ids, ["200", "180"]);
}

#[test]
fn a_moved_conversation_without_older_posts_ends_the_list() {
    let list = moved_conversation(&["300"]);
    let r = read_to_end(list, Some(until("200", Some("200"), &[])));
    assert!(r.ids.is_empty() && r.plan.passed);
}

#[test]
fn a_conversation_does_not_repeat_or_drop_posts_wherever_the_page_ends() {
    for limit in 1..=4 {
        let mut cur = None;
        let mut seen: Vec<String> = Vec::new();
        for _ in 0..6 {
            let r = read(with_conversation(), cur, limit);
            seen.extend(r.ids);
            if !r.plan.overflow {
                break;
            }
            cur = r.plan.next;
        }
        assert_eq!(seen, ["300", "50", "200", "180", "170"], "{limit}");
    }
}

#[test]
fn a_deleted_boundary_is_passed_by_the_order_of_the_entry() {
    // 境界の 190 は消えている。組の親 50 は境界より小さいが、組の順は 200 なので通過にしない
    let r = read(with_conversation(), after("190"), 5);
    assert_eq!(r.ids, ["180", "170"]);
}

#[test]
fn a_deleted_boundary_inside_a_conversation_loses_nothing_after_it() {
    // 境界は組の親 60（組の順 200）で、消えている。まだ返していない 200 以降を返す
    let r = read(with_conversation(), Some(until("60", Some("200"), &[])), 5);
    assert_eq!(r.ids, ["200", "180", "170"]);
}

#[test]
fn a_conversation_moved_up_by_a_new_reply_does_not_restart_the_list_there() {
    // 境界は親 50（組の順 200）。新しい返信 400 が付いて組が先頭へ動いた
    let list = moved_conversation(&["300", "180"]);
    let r = read(list, Some(until("50", Some("200"), &[])), 5);
    assert_eq!(r.ids, ["200", "180"]);
}

#[test]
fn a_conversation_on_the_screen_takes_the_newest_id_that_follows_as_its_order() {
    let tape = screens(&[posts(&["300", "50", "200", "180"])]);
    let raw = rank(tape.view(), true).raw;
    let raw: Vec<&str> = raw.iter().flatten().map(String::as_str).collect();
    assert_eq!(raw, ["300", "200", "200", "180"]);
}

#[test]
fn a_page_ending_with_a_repost_continues_after_it() {
    let list = vec![post("300"), retweet("250", "20"), post("200"), post("100")];
    let first = read(list.clone(), None, 2);
    assert_eq!(first.ids, ["300", "250"]);
    assert_eq!(read(list, first.plan.next, 5).ids, ["200", "100"]);
    // 画面のリポストは並び順が分からないので、位置は進めず ID を覚える
    let list = ["310", "300"].map(post).into_iter();
    let windows = [list
        .chain([repost("20"), post("200"), post("100")])
        .collect()];
    let first = first_screen(&windows, 3);
    assert_eq!(first.ids, ["310", "300", "20"]);
    let next = first.plan.next.clone().unwrap();
    assert_eq!(next.reposts, ["20"]);
    let list = vec![
        post("310"),
        post("300"),
        retweet("250", "20"),
        post("200"),
        post("100"),
    ];
    assert_eq!(read_to_end(list, Some(next)).ids, ["200", "100"]);
}

// 画面のリポストの前の1件は固定投稿かもしれないので、位置を進めず、間に入る投稿を失わない
#[test]
fn a_first_post_before_a_repost_on_the_screen_is_not_a_position() {
    let screen = [vec![post("260"), repost("20"), post("200"), post("100")]];
    let next = first_screen(&screen, 1).plan.next.unwrap();
    assert_eq!(next.pinned, Some(true));
    let list = vec![
        pinned("260"),
        retweet("280", "20"),
        post("200"),
        post("100"),
    ];
    assert_eq!(read_to_end(list, Some(next)).ids, ["280", "200", "100"]);
}

// 固定投稿の ID は返した一覧と分けて持つ
#[test]
fn a_returned_pinned_post_is_kept_apart_from_the_returned_posts() {
    let list = vec![pinned("100"), post("300"), post("200"), post("90")];
    let next = read(list.clone(), None, 3).plan.next.unwrap();
    assert_eq!(next.pins, ["100"]);
    assert!(!next.earlier.contains(&"100".to_string()));
    assert_eq!(read(list, Some(next), 5).ids, ["90"]);
}

// 固定投稿は毎回計算し直すので、本来の位置でも失わない
#[test]
fn a_pinned_post_is_returned_at_its_own_place_when_it_comes_again() {
    let list = vec![pinned("100"), post("300"), post("100"), post("90")];
    let first = read(list.clone(), after("200"), 5);
    assert_eq!(first.ids, ["100", "90"]);
}

#[test]
fn an_old_cursor_without_top_continues() {
    // 1.2.7 までの cursor は、位置と組の並び順だけを持つ
    let mut old = until("60", Some("200"), &[]);
    old.top = None;
    let mut list = posts(&["300"]);
    list.extend(group("200", &["50", "60", "200"]));
    list.extend(posts(&["180"]));
    assert_eq!(read(list, Some(old), 5).ids, ["200", "180"]);
}

#[test]
fn a_cursor_of_thirty_digit_ids_is_made() {
    let base = "9".repeat(28);
    let ids: Vec<String> = (10..99).rev().map(|n| format!("{base}{n}")).collect();
    let list: Vec<Post> = ids.iter().map(|i| post(i)).collect();
    let next = take(&responses(&[list]), None, 80, true).plan.next.unwrap();
    let binding = Binding {
        tool: "get_my_posts",
        account: "main",
        user_name: "alice",
        conditions: "h",
    };
    assert!(cursor::encode(&binding, &next).is_some());
}

#[test]
fn a_post_with_a_created_at() {
    let mut p = post("1");
    p.created_at = Some("Wed Oct 10 20:19:24 +0000 2018".into());
    assert_eq!(post_time(&p), 1_539_202_764);
}

#[test]
fn a_post_without_a_created_at_uses_the_snowflake_id() {
    assert_eq!(post_time(&post("1")), 1_288_834_974);
}

#[test]
fn a_created_at_that_does_not_parse_uses_the_snowflake_id() {
    let mut p = post("1");
    p.created_at = Some("yesterday".into());
    assert_eq!(post_time(&p), 1_288_834_974);
}

/// 同じ投稿が、返信の組の親と、本来の位置の2か所に出る一覧
fn with_a_parent_shown_twice() -> Vec<Post> {
    let mut list = posts(&["300"]);
    list.extend(group("250", &["100", "250"]));
    list.extend(posts(&["200", "150", "110", "100", "90"]));
    list
}

#[test]
fn a_post_shown_in_two_places_hides_nothing_between_them() {
    let all = ["300", "100", "250", "200", "150", "110", "90"];
    let list = with_a_parent_shown_twice();
    for limit in 1..=7 {
        let first = read(list.clone(), None, limit);
        assert_eq!(first.ids, all[..limit], "{limit}");
        if limit < 7 {
            assert_eq!(read(list.clone(), first.plan.next, 9).ids, all[limit..]);
        }
    }
    let screen = posts(&["300", "100", "250", "200", "150", "110", "100", "90"]);
    assert_eq!(first_screen(&[screen], 20).ids, all);
}

#[test]
fn a_position_shown_in_two_places_stays_at_its_own_order() {
    // 100 を固定投稿として自分の並び順の位置で返した後に、返信 250 の組の親としても出る
    let r = read(
        with_a_parent_shown_twice(),
        Some(until("100", Some("100"), &[])),
        9,
    );
    assert_eq!(r.ids, ["90"]);
}

#[test]
fn different_reposts_of_the_same_post_are_all_returned() {
    let list = vec![
        post("300"),
        retweet("250", "20"),
        post("240"),
        retweet("230", "20"),
        post("200"),
    ];
    assert_eq!(read(list, None, 9).ids, ["300", "250", "240", "230", "200"]);
}

#[test]
fn a_repost_of_a_returned_post_hides_nothing_on_the_screen() {
    let window = vec![
        post("300"),
        repost("20"),
        post("200"),
        repost("30"),
        repost("20"),
        post("100"),
        post("90"),
    ];
    let windows = [window];
    let first = first_screen(&windows, 3);
    assert_eq!(first.ids, ["300", "20", "200"]);
    let list = vec![
        post("300"),
        retweet("250", "20"),
        post("200"),
        retweet("190", "30"),
        retweet("185", "20"),
        post("100"),
        post("90"),
    ];
    let rest = read_to_end(list, first.plan.next).ids;
    assert_eq!(rest, ["190", "185", "100", "90"]);
}

#[test]
fn reposts_of_a_returned_post_are_returned_from_the_responses() {
    let mut list = vec![post("300")];
    list.extend(group("260", &["100", "260"]));
    list.extend([
        retweet("250", "100"),
        retweet("245", "100"),
        post("240"),
        post("200"),
    ]);
    let all = ["300", "100", "260", "250", "245", "240", "200"];
    for limit in 1..7 {
        let first = read(list.clone(), None, limit);
        assert_eq!(first.ids, all[..limit], "{limit}");
        let rest = read(list.clone(), first.plan.next, 9).ids;
        assert_eq!(rest, all[limit..], "{limit}");
    }
}
