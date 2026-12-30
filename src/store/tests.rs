use super::*;
use crate::alert::{EventRow, Topic};
use crate::route::RouteHop;
use crate::route::testing::{DEST, ip, round, route};
use crate::send::Service;
use crate::send::queue::Post;

const MINUTE: Millis = 60_000;

fn open() -> (tempfile::TempDir, Store) {
    let dir = tempfile::tempdir().unwrap();
    let store = Store::open(&dir.path().join("sub/history.db")).unwrap();
    (dir, store)
}

fn rounds(store: &Store, target: i64, from: Millis, to: Millis) -> Vec<Round> {
    let mut all = Vec::new();
    store.each_round(target, from, to, |r| all.push(r.clone())).unwrap();
    all
}

/// Mỗi 10 giây một vòng, tính cả hai đầu.
fn fill(store: &mut Store, target: i64, from: Millis, to: Millis, text: &str) {
    let batch: Vec<_> = (from..=to).step_by(10_000).map(|at| (target, Arc::new(round(at, text)))).collect();
    store.add_rounds(&batch).unwrap();
}

#[test]
fn rounds_round_trip() {
    let (_dir, mut store) = open();
    let a = store.add_target("a", ip(1), 2500).unwrap();
    let b = store.add_target("b", ip(2), 2500).unwrap();
    let saved = [round(1000, "1 * !3"), round(2000, "1 2 D"), round(3000, "")];
    let mut batch: Vec<_> = saved.iter().map(|r| (a, Arc::new(r.clone()))).collect();
    batch.push((b, Arc::new(round(1500, "5"))));
    store.add_rounds(&batch).unwrap();
    assert_eq!(rounds(&store, a, 1000, 2000), saved[..2]);
    assert_eq!(rounds(&store, a, 0, 9999), saved);
    assert_eq!(rounds(&store, b, 0, 9999).len(), 1);
}

#[test]
fn targets_survive_reopening() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("history.db");
    let expected = {
        let store = Store::open(&path).unwrap();
        let id = store.add_target("vnexpress.net", ip(1), 2500).unwrap();
        store.add_target("8.8.8.8", ip(2), 1000).unwrap();
        let changed = TargetRow { id, host: "vnexpress.net".into(), addr: ip(3), interval_ms: 5000, paused: true };
        store.update_target(&changed).unwrap();
        assert_eq!(store.targets().unwrap()[0], changed);
        store.targets().unwrap()
    };
    assert_eq!(expected.len(), 2);
    assert_eq!(Store::open(&path).unwrap().targets().unwrap(), expected);
}

#[test]
fn same_address_twice_is_refused() {
    let (_dir, store) = open();
    store.add_target("dns.google", ip(8), 2500).unwrap();
    assert!(store.add_target("8.8.8.8", ip(8), 2500).is_err());
    assert_eq!(store.targets().unwrap().len(), 1);
}

#[test]
fn removing_a_target_removes_its_data() {
    let (_dir, mut store) = open();
    let a = store.add_target("a", ip(1), 2500).unwrap();
    let b = store.add_target("b", ip(2), 2500).unwrap();
    for id in [a, b] {
        fill(&mut store, id, 0, MINUTE, "1 D");
        store.add_route(id, 0, MINUTE, true, &route("1 D")).unwrap();
    }
    store.remove_target(a).unwrap();
    assert_eq!(store.targets().unwrap().len(), 1);
    assert_eq!((rounds(&store, a, 0, MINUTE).len(), store.routes(a).unwrap().len()), (0, 0));
    assert_eq!((rounds(&store, b, 0, MINUTE).len(), store.routes(b).unwrap().len()), (7, 1));
}

#[test]
fn routes_round_trip() {
    let (_dir, store) = open();
    let target = store.add_target("a", DEST, 2500).unwrap();
    let first = store.add_route(target, 0, 1000, true, &route("1 * D")).unwrap();
    let second = store.add_route(target, 2000, 2000, false, &route("1 7|8")).unwrap();
    store.update_route(first, 1500, &route("1 2 D")).unwrap();
    assert_eq!(
        store.routes(target).unwrap(),
        [
            RouteRow { id: first, first: 0, last: 1500, baseline: true, route: route("1 2 D") },
            RouteRow { id: second, first: 2000, last: 2000, baseline: false, route: route("1 7|8") },
        ]
    );
}

#[test]
fn sides_cover_ten_minutes() {
    let (_dir, mut store) = open();
    let target = store.add_target("a", DEST, 2500).unwrap();
    fill(&mut store, target, 0, 15 * MINUTE, "1 D");
    fill(&mut store, target, 15 * MINUTE + 10_000, 30 * MINUTE, "1 *");
    store.add_route(target, 0, 30 * MINUTE, true, &route("1 D")).unwrap();
    let row = &store.routes(target).unwrap()[0];
    let destination = |side| store.end_stats(target, row, side).unwrap()[1];
    assert_eq!((destination(End::Head).sent, destination(End::Head).lost), (61, 0));
    assert_eq!((destination(End::Tail).sent, destination(End::Tail).lost), (61, 61));
}

/// Hai đường nối tiếp nhau, mỗi đường 20 phút.
fn two_routes(store: &mut Store) -> (i64, Vec<RouteRow>) {
    let target = store.add_target("a", DEST, 2500).unwrap();
    fill(store, target, 0, 20 * MINUTE, "1 2 D");
    fill(store, target, 21 * MINUTE, 41 * MINUTE, "1 7 *");
    store.add_route(target, 0, 20 * MINUTE, true, &route("1 2 D")).unwrap();
    store.add_route(target, 21 * MINUTE, 41 * MINUTE, false, &route("1 7 *")).unwrap();
    (target, store.routes(target).unwrap())
}

fn all_sides(store: &Store, target: i64, rows: &[RouteRow]) -> Vec<Vec<HopStats>> {
    let sides = rows.iter().flat_map(|row| [End::Head, End::Tail].map(|side| (row, side)));
    sides.map(|(row, side)| store.end_stats(target, row, side).unwrap()).collect()
}

#[test]
fn prune_keeps_the_numbers_of_old_changes() {
    let (_dir, mut store) = open();
    let (target, rows) = two_routes(&mut store);
    let before = all_sides(&store, target, &rows);
    assert_eq!(before[0][2].sent, 61);
    store.prune(60 * MINUTE).unwrap();
    assert_eq!(rounds(&store, target, 0, 60 * MINUTE), []);
    assert_eq!(all_sides(&store, target, &rows), before);
}

#[test]
fn pruning_step_by_step_loses_nothing() {
    let (_dir, mut store) = open();
    let (target, rows) = two_routes(&mut store);
    let before = all_sides(&store, target, &rows);
    for minute in 1..=60 {
        store.prune(minute * MINUTE).unwrap();
        assert_eq!(all_sides(&store, target, &rows), before, "sau phút {minute}");
    }
}

#[test]
fn a_route_that_resumes_gets_a_fresh_tail() {
    let (_dir, mut store) = open();
    let target = store.add_target("a", DEST, 2500).unwrap();
    fill(&mut store, target, 0, 20 * MINUTE, "1 D");
    let id = store.add_route(target, 0, 20 * MINUTE, true, &route("1 D")).unwrap();
    store.prune(60 * MINUTE).unwrap();
    fill(&mut store, target, 90 * MINUTE, 100 * MINUTE, "1 *");
    store.update_route(id, 100 * MINUTE, &route("1 D")).unwrap();
    let row = &store.routes(target).unwrap()[0];
    let tail = store.end_stats(target, row, End::Tail).unwrap();
    assert_eq!((tail[1].sent, tail[1].lost), (61, 61));
}

fn minutes(store: &Store, target: i64) -> Vec<Minute> {
    let mut all = Vec::new();
    store.each_minute(target, 0, Millis::MAX, |minute| all.push(minute.clone())).unwrap();
    all
}

#[test]
fn minutes_survive_the_disk() {
    let (_dir, mut store) = open();
    let target = store.add_target("a", DEST, 2500).unwrap();
    let measured = [round(0, "1 * D"), round(30_000, "1 2 *"), round(MINUTE, "1 !1"), round(2 * MINUTE, "* * *")];
    let batch: Vec<_> = measured.iter().map(|r| (target, Arc::new(r.clone()))).collect();
    store.add_rounds(&batch).unwrap();
    store.summarize(3 * MINUTE).unwrap();
    let mut expected = Minutes::default();
    let mut finished: Vec<_> = measured.iter().filter_map(|round| expected.add(round)).collect();
    finished.extend(expected.finish());
    assert_eq!(minutes(&store, target), finished);
    assert_eq!(finished.len(), 3);
}

#[test]
fn summarizing_again_changes_nothing() {
    let (_dir, mut store) = open();
    let target = store.add_target("a", DEST, 2500).unwrap();
    fill(&mut store, target, 0, 10 * MINUTE, "1 D");
    store.summarize(5 * MINUTE).unwrap();
    assert_eq!(store.summarized_until(target, Millis::MAX).unwrap(), Some(5 * MINUTE));
    let before = minutes(&store, target);
    store.summarize(5 * MINUTE).unwrap();
    assert_eq!(minutes(&store, target), before);
    store.summarize(10 * MINUTE).unwrap();
    let after = minutes(&store, target);
    assert_eq!((after.len(), &after[..5]), (10, &before[..]));
    assert!(after.iter().all(|minute| minute.destination.bucket.sent == 6), "phút nào cũng đủ, không bị tính hai lần");
}

#[test]
fn unfinished_minute_waits() {
    let (_dir, mut store) = open();
    let target = store.add_target("a", DEST, 2500).unwrap();
    fill(&mut store, target, 0, 2 * MINUTE + 30_000, "1 D");
    store.summarize(2 * MINUTE + 30_000).unwrap();
    assert_eq!(minutes(&store, target).len(), 2);
    assert_eq!(store.summarized_until(store.add_target("b", ip(9), 2500).unwrap(), Millis::MAX).unwrap(), None);
}

/// Đồng hồ của máy từng chạy sai về phía trước, nay đã được chỉnh lại.
#[test]
fn summary_goes_on_after_the_clock_is_set_back() {
    let (_dir, mut store) = open();
    let target = store.add_target("a", DEST, 2500).unwrap();
    fill(&mut store, target, 500 * MINUTE, 510 * MINUTE, "1 D");
    store.summarize(510 * MINUTE).unwrap();
    fill(&mut store, target, 0, 10 * MINUTE, "1 D");
    store.summarize(5 * MINUTE).unwrap();
    store.summarize(10 * MINUTE).unwrap();
    let times: Vec<_> = minutes(&store, target).iter().map(|minute| minute.at / MINUTE).collect();
    assert_eq!(times, (0..10).chain(500..510).collect::<Vec<_>>());
}

#[test]
fn summary_outlives_the_detail() {
    let (_dir, mut store) = open();
    let target = store.add_target("a", DEST, 2500).unwrap();
    fill(&mut store, target, 0, 10 * MINUTE, "1 D");
    store.summarize(10 * MINUTE).unwrap();
    store.prune(10 * MINUTE).unwrap();
    assert_eq!(store.oldest_round(target).unwrap(), Some(10 * MINUTE));
    assert_eq!(minutes(&store, target).len(), 10);
    store.prune_minutes(4 * MINUTE).unwrap();
    assert_eq!(minutes(&store, target).first().unwrap().at, 4 * MINUTE);
    store.remove_target(target).unwrap();
    assert_eq!(minutes(&store, target), []);
}

/// Tệp lịch sử có đúng cấu trúc mà bản 0.1 tạo ra, với một đích.
fn version_1() -> (tempfile::TempDir, std::path::PathBuf, Connection) {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("history.db");
    let old = Connection::open(&path).unwrap();
    old.execute_batch(
        "CREATE TABLE targets(
            id INTEGER PRIMARY KEY AUTOINCREMENT, host TEXT NOT NULL, addr TEXT NOT NULL UNIQUE,
            interval_ms INTEGER NOT NULL, paused INTEGER NOT NULL DEFAULT 0
        ) STRICT;
        CREATE TABLE rounds(target INTEGER NOT NULL, at INTEGER NOT NULL, hops BLOB NOT NULL, PRIMARY KEY(target, at)) STRICT, WITHOUT ROWID;
        CREATE TABLE routes(
            id INTEGER PRIMARY KEY AUTOINCREMENT, target INTEGER NOT NULL, first INTEGER NOT NULL, last INTEGER NOT NULL,
            baseline INTEGER NOT NULL, reached INTEGER NOT NULL, hops TEXT NOT NULL, head TEXT, tail TEXT
        ) STRICT;
        INSERT INTO targets(host, addr, interval_ms) VALUES('a', '9.9.9.9', 2500);
        PRAGMA user_version = 1;",
    )
    .unwrap();
    (dir, path, old)
}

#[test]
fn version_1_history_opens() {
    let (_dir, path, old) = version_1();
    old.execute("INSERT INTO rounds VALUES(1, 5000, x'00')", ()).unwrap();
    drop(old);
    let mut store = Store::open(&path).unwrap();
    store.summarize(MINUTE).unwrap();
    assert_eq!(minutes(&store, 1).len(), 1);
    assert_eq!(rounds(&store, 1, 0, MINUTE).len(), 1);
}

#[test]
fn old_history_is_searched_once() {
    let (_dir, path, old) = version_1();
    // Mất kết nối từ giây 100 tới giây 150, rồi mất tiếp ở cuối. Đổi đường ở giây 200.
    let text = |at: Millis| if (100..150).contains(&at) || at >= 270 { "1 *" } else { "1 D" };
    for at in (0..=300).step_by(10) {
        old.execute("INSERT INTO rounds VALUES(1, ?1, ?2)", (at * 1000, encode_hops(&round(0, text(at)).hops))).unwrap();
    }
    let insert = "INSERT INTO routes(target, first, last, baseline, reached, hops) VALUES(1, ?1, ?2, ?3, 1, '10.0.0.1 9.9.9.9')";
    old.execute(insert, (0, 199_000, true)).unwrap();
    old.execute(insert, (200_000, 300_000, false)).unwrap();
    drop(old);
    for _ in 0..2 {
        let events = Store::open(&path).unwrap().recent_events(10).unwrap();
        let events: Vec<_> = events.iter().map(|e| (e.topic, e.first, e.last, e.cut, e.route())).collect();
        let ping = Topic::Ping;
        assert_eq!(
            events,
            [
                (ping, 100_000, Some(150_000), false, None),
                (Topic::Route, 200_000, Some(200_000), false, Some(2)),
                (ping, 270_000, Some(300_000), true, None),
            ]
        );
    }
    // Hai kết nối cùng mở tệp cũ: bên tới sau thấy việc đã xong thì không làm lại.
    let store = Store::open(&path).unwrap();
    store.prune_events(Millis::MAX).unwrap();
    store.upgrade().unwrap();
    assert_eq!(store.recent_events(10).unwrap(), []);
}

fn event(id: i64, target: i64, first: Millis, last: Option<Millis>) -> EventRow {
    EventRow { id, target, topic: Topic::Ping, first, last, cut: false, detail: format!("việc {id}") }
}

#[test]
fn events_survive_the_disk() {
    let (_dir, mut store) = open();
    let target = store.add_target("a", ip(1), 2500).unwrap();
    assert_eq!(store.last_event().unwrap(), 0);
    let mut saved = [event(1, target, 1000, Some(2000)), event(2, target, 5000, None), event(3, 77, 3000, Some(3000))];
    store.save_events(&saved).unwrap();
    assert_eq!(store.last_event().unwrap(), 3);
    assert_eq!(store.recent_events(10).unwrap(), [saved[0].clone(), saved[2].clone(), saved[1].clone()], "theo giờ, không theo mã");
    assert_eq!(store.recent_events(1).unwrap(), saved[1..2]);
    let ids = |from, to| store.events(target, from, to).unwrap().iter().map(|e| e.id).collect::<Vec<_>>();
    assert_eq!((ids(0, 999), ids(2000, 4999), ids(2001, 9000), ids(90_000, 99_000)), (vec![], vec![1], vec![2], vec![2]));

    saved[1].last = Some(6000);
    store.save_events(&saved[1..2]).unwrap();
    assert_eq!(store.events(target, 0, 9000).unwrap(), saved[..2]);
    store.prune_events(2500).unwrap();
    assert_eq!(store.events(target, 0, 9000).unwrap(), saved[1..2]);
    store.remove_target(target).unwrap();
    assert_eq!(store.recent_events(10).unwrap(), saved[2..]);
}

#[test]
fn event_left_open_ends_at_the_last_measurement() {
    let (_dir, mut store) = open();
    let measured = store.add_target("a", ip(1), 2500).unwrap();
    fill(&mut store, measured, 0, MINUTE, "1 *");
    store.save_events(&[event(1, measured, 5000, None), event(2, measured, 1000, Some(2000)), event(3, 77, 3000, None)]).unwrap();
    store.cut_open_events().unwrap();
    let ends: Vec<_> = store.recent_events(10).unwrap().iter().map(|e| (e.id, e.last, e.cut)).collect();
    assert_eq!(ends, [(2, Some(2000), false), (3, Some(3000), true), (1, Some(MINUTE), true)]);
}

#[test]
fn unsent_posts_survive_the_disk() {
    let (_dir, mut store) = open();
    let target = store.add_target("a", ip(1), 2500).unwrap();
    let events = [event(1, target, 1000, Some(2000)), event(2, 77, 3000, None), event(3, target, 5000, None)];
    store.save_events(&events).unwrap();
    let post = |index: usize, is_known, fine| Post { event: events[index].clone(), is_known, fine };
    let (zalo, telegram) = (vec![post(0, true, None), post(1, false, Some(9000)), post(2, true, None)], vec![post(2, false, None)]);
    assert_eq!(store.posts(Service::Zalo).unwrap(), []);
    store.save_posts(Service::Zalo, &telegram).unwrap();
    store.save_posts(Service::Zalo, &zalo).unwrap();
    store.save_posts(Service::Telegram, &telegram).unwrap();
    assert_eq!((store.posts(Service::Zalo).unwrap(), store.posts(Service::Telegram).unwrap()), (zalo.clone(), telegram));
    store.remove_target(target).unwrap();
    // Mã của sự việc đã xoá có thể được dùng lại cho sự việc mới.
    store.save_events(&events[2..]).unwrap();
    assert_eq!((store.posts(Service::Zalo).unwrap(), store.posts(Service::Telegram).unwrap()), (zalo[1..2].to_vec(), vec![]));
}

#[test]
fn ipv6_is_stored_next_to_ipv4() {
    let dir = tempfile::tempdir().unwrap();
    let mut store = Store::open(&dir.path().join("a.db")).unwrap();
    let (four, six): (IpAddr, IpAddr) = ("192.0.2.1".parse().unwrap(), "2001:db8::1".parse().unwrap());
    let id = store.add_target("a.vn", six, 1000).unwrap();
    store.add_target("a.vn", four, 1000).unwrap();
    let names: Vec<_> = store.targets().unwrap().iter().map(|row| (row.addr, row.name())).collect();
    assert_eq!(names, [(six, "a.vn (IPv6)".into()), (four, "a.vn".into())]);
    let plain = TargetRow { id, host: six.to_string(), addr: six, interval_ms: 1000, paused: false };
    assert_eq!(plain.name(), "2001:db8::1", "địa chỉ thì đã rõ là IPv6");

    let hops: Vec<HopResult> = [ReplyKind::Transit, ReplyKind::Destination, ReplyKind::Unreachable]
        .into_iter()
        .flat_map(|kind| [four, six].map(|from| HopResult::Reply { from, rtt_us: 0x0102_0304, kind }))
        .chain([HopResult::Lost])
        .collect();
    store.add_rounds(&[(id, Arc::new(Round { at: 5, hops: hops.clone() }))]).unwrap();
    let mut read = Vec::new();
    store.each_round(id, 0, 9, |round| read.push(round.hops.clone())).unwrap();
    assert_eq!(read, [hops]);

    let hop = |addr, others| RouteHop { addr, others };
    let route = Route { hops: vec![hop(Some(six), vec![four]), hop(None, vec![]), hop(Some(six), vec![])], reached: true };
    store.add_route(id, 1, 2, true, &route).unwrap();
    assert_eq!(store.routes(id).unwrap()[0].route, route);
}
