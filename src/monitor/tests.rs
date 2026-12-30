use super::*;
use crate::alert::Limit;
use crate::model::now_ms;
use crate::route::testing::{DEST, ip, round, route};
use crate::stats::hop_stats;
use crate::store::Store;
use std::net::Ipv4Addr;
use std::sync::Mutex;
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::time::{Duration, Instant};

mod send;

/// Phát lại kịch bản của mỗi địa chỉ, và đợi kịch bản mới cho tới khi bị dừng.
#[derive(Default)]
struct Script {
    rounds: Mutex<HashMap<IpAddr, Vec<Report>>>,
    hosts: Mutex<HashMap<String, Vec<IpAddr>>>,
    running: AtomicUsize,
    intervals: Mutex<Vec<u32>>,
    /// Máy này không cho gửi ping.
    forbidden: AtomicBool,
    dns_down: AtomicBool,
    /// Số lần hỏi tên mà không được.
    unanswered: AtomicUsize,
    /// Kết quả thử của từng cổng. Cổng không có ở đây thì im lặng.
    ports: Mutex<HashMap<(IpAddr, Port), Outcome>>,
    /// Đã thử những cổng nào, cũ trước.
    checks: Mutex<Vec<(IpAddr, Port)>>,
}

impl Script {
    fn play(&self, target: IpAddr, rounds: Vec<Round>) {
        let reports = rounds.into_iter().map(|round| Report { round, send_error: None }).collect();
        self.rounds.lock().unwrap().insert(target, reports);
    }
}

impl Network for Script {
    fn probe(&self, target: IpAddr, control: &Control, report: &mut dyn FnMut(Report)) -> io::Result<()> {
        if self.forbidden.load(Ordering::SeqCst) {
            return Err(io::ErrorKind::PermissionDenied.into());
        }
        self.running.fetch_add(1, Ordering::SeqCst);
        loop {
            let mut scripts = self.rounds.lock().unwrap();
            // Xét trong lúc giữ khoá, để lần đo đã dừng không lấy mất kịch bản dành cho lần sau.
            if control.is_stopped() {
                break;
            }
            let script = scripts.remove(&target).unwrap_or_default();
            drop(scripts);
            script.into_iter().for_each(&mut *report);
            std::thread::sleep(Duration::from_millis(2));
            self.intervals.lock().unwrap().push(control.interval_ms());
        }
        self.running.fetch_sub(1, Ordering::SeqCst);
        Ok(())
    }
    fn lookup(&self, host: &str) -> Result<Vec<IpAddr>, String> {
        self.hosts.lock().unwrap().get(host).cloned().ok_or(format!("Không tìm thấy “{host}”."))
    }
    fn name_of(&self, addr: IpAddr) -> io::Result<Option<String>> {
        if self.dns_down.load(Ordering::SeqCst) {
            self.unanswered.fetch_add(1, Ordering::SeqCst);
            return Err(io::ErrorKind::TimedOut.into());
        }
        Ok((addr == ip(1)).then(|| "cong.nha".to_owned()))
    }
    fn check(&self, addr: IpAddr, port: Port) -> Outcome {
        self.checks.lock().unwrap().push((addr, port));
        self.ports.lock().unwrap().get(&(addr, port)).cloned().unwrap_or(Outcome::Silent)
    }
}

struct Lab {
    dir: tempfile::TempDir,
    network: Arc<Script>,
    courier: Arc<send::Courier>,
}

impl Lab {
    fn new() -> Self {
        Self { dir: tempfile::tempdir().unwrap(), network: Arc::default(), courier: Arc::default() }
    }
    fn path(&self) -> std::path::PathBuf {
        self.dir.path().join("history.db")
    }
    fn start(&self) -> Monitor {
        let quick = Duration::from_millis(20);
        self.start_at(Pace {
            names: quick,
            socket: quick,
            port: Duration::from_millis(3),
            suspect: Duration::from_millis(1),
            ..self.pace()
        })
    }
    /// Nhịp thật, chỉ có việc đưa tin là nhanh gấp trăm lần.
    fn pace(&self) -> Pace {
        Pace { chat: Tempo::CHAT.faster(100), desktop: Tempo::DESKTOP.faster(100), listen: Duration::from_millis(5), ..PACE }
    }
    fn start_at(&self, pace: Pace) -> Monitor {
        Monitor::paced(&self.path(), self.network.clone(), self.courier.clone(), || (), pace).unwrap()
    }
    fn answer(&self, port: Port, outcome: Outcome) {
        self.network.ports.lock().unwrap().insert((DEST, port), outcome);
    }
    fn checks(&self, port: Port) -> usize {
        self.network.checks.lock().unwrap().iter().filter(|check| **check == (DEST, port)).count()
    }
}

fn wait_for(monitor: &Monitor, what: &str, ready: impl Fn(&State) -> bool) {
    let deadline = Instant::now() + Duration::from_secs(5);
    while !ready(&monitor.state()) {
        assert!(Instant::now() < deadline, "đợi mãi không thấy: {what}");
        std::thread::sleep(Duration::from_millis(3));
    }
}

/// Các vòng cách nhau 1 giây, bắt đầu từ `start`.
fn rounds(start: Millis, parts: &[(usize, &str)]) -> Vec<Round> {
    let texts = parts.iter().flat_map(|(times, text)| std::iter::repeat_n(*text, *times));
    texts.enumerate().map(|(i, text)| round(start + i as Millis * 1000, text)).collect()
}

#[test]
fn rounds_reach_state_and_disk() {
    let lab = Lab::new();
    let start = now_ms() - 60_000;
    let played = rounds(start, &[(10, "1 2 D")]);
    lab.network.play(DEST, played.clone());
    let monitor = lab.start();
    monitor.add(" 9.9.9.9 ", Family::Auto);
    wait_for(&monitor, "10 vòng", |s| s.targets.first().is_some_and(|t| t.recent.len() == 10));
    wait_for(&monitor, "tên máy", |s| s.names.get(&ip(1)) == Some(&Some("cong.nha".into())));
    assert_eq!(monitor.state().names.get(&ip(2)), Some(&None));
    drop(monitor);

    let store = Store::open(&lab.path()).unwrap();
    let target = store.targets().unwrap()[0].clone();
    assert_eq!((target.host.as_str(), target.addr, target.interval_ms), ("9.9.9.9", DEST, 2500));
    let mut saved = Vec::new();
    store.each_round(target.id, 0, now_ms(), |r| saved.push(r.clone())).unwrap();
    assert_eq!(saved, played);
    let routes = store.routes(target.id).unwrap();
    assert_eq!(routes.len(), 1);
    assert_eq!((routes[0].baseline, routes[0].first, routes[0].last), (true, start, start + 9000));
}

#[test]
fn route_change_is_recorded_once() {
    let lab = Lab::new();
    let start = now_ms() - 60_000;
    lab.network.play(DEST, rounds(start, &[(10, "1 2 D"), (3, "* * *"), (10, "1 7 D")]));
    let monitor = lab.start();
    monitor.add("9.9.9.9", Family::Auto);
    wait_for(&monitor, "23 vòng", |s| s.targets.first().is_some_and(|t| t.recent.len() == 23));
    let expected = [(start, start + 9_000, true, route("1 2 D")), (start + 13_000, start + 22_000, false, route("1 7 D"))];
    let summary = |rows: &[RouteRow]| rows.iter().map(|r| (r.first, r.last, r.baseline, r.route.clone())).collect::<Vec<_>>();
    assert_eq!(summary(&monitor.state().targets[0].routes), expected);
    drop(monitor);
    let store = Store::open(&lab.path()).unwrap();
    assert_eq!(summary(&store.routes(1).unwrap()), expected);
}

#[test]
fn change_while_closed_is_found_on_restart() {
    let lab = Lab::new();
    let start = now_ms() - 600_000;
    lab.network.play(DEST, rounds(start, &[(5, "1 2 D")]));
    let monitor = lab.start();
    monitor.add("9.9.9.9", Family::Auto);
    wait_for(&monitor, "lần chạy đầu", |s| s.targets.first().is_some_and(|t| t.recent.len() == 5));
    drop(monitor);

    lab.network.play(DEST, rounds(start + 300_000, &[(5, "1 7 D")]));
    let monitor = lab.start();
    wait_for(&monitor, "lần chạy sau", |s| s.targets[0].recent.len() == 10);
    let state = monitor.state();
    assert_eq!(state.targets[0].routes.len(), 2);
    assert_eq!((state.targets[0].routes[1].baseline, state.targets[0].routes[1].first), (false, start + 300_000));
}

#[test]
fn same_route_after_restart_continues() {
    let lab = Lab::new();
    let start = now_ms() - 600_000;
    lab.network.play(DEST, rounds(start, &[(5, "1 2 D")]));
    let monitor = lab.start();
    monitor.add("9.9.9.9", Family::Auto);
    wait_for(&monitor, "lần chạy đầu", |s| s.targets.first().is_some_and(|t| t.recent.len() == 5));
    drop(monitor);
    lab.network.play(DEST, rounds(start + 300_000, &[(5, "1 2 D")]));
    let monitor = lab.start();
    wait_for(&monitor, "lần chạy sau", |s| s.targets[0].recent.len() == 10);
    let state = monitor.state();
    assert_eq!(state.targets[0].routes.len(), 1);
    assert_eq!(state.targets[0].routes[0].last, start + 304_000);
}

#[test]
fn adding_a_target_twice_is_refused() {
    let lab = Lab::new();
    lab.network.hosts.lock().unwrap().insert("dns.quad9.net".into(), vec![DEST]);
    let monitor = lab.start();
    monitor.add("9.9.9.9", Family::Auto);
    monitor.add("https://dns.quad9.net/abc", Family::Auto);
    wait_for(&monitor, "lời báo trùng", |s| s.add_error.as_ref().is_some_and(|e| e.contains("đã có trong danh sách")));
    assert_eq!(monitor.state().targets.len(), 1);
    assert!(monitor.state().adding.is_empty());
}

#[test]
fn bad_input_leaves_a_message_and_a_good_one_clears_it() {
    let lab = Lab::new();
    let monitor = lab.start();
    monitor.add("hai từ", Family::Auto);
    wait_for(&monitor, "lời báo sai tên", |s| s.add_error.as_ref().is_some_and(|e| e.contains("không phải tên miền")));
    monitor.add("khong-co.vn", Family::Auto);
    wait_for(&monitor, "lời báo không tìm thấy", |s| s.add_error.as_ref().is_some_and(|e| e.contains("khong-co.vn")));
    monitor.add("9.9.9.9", Family::Auto);
    wait_for(&monitor, "đích mới", |s| s.targets.len() == 1 && s.add_error.is_none());
}

#[test]
fn pausing_stops_probing_and_survives_restart() {
    let lab = Lab::new();
    let running = || lab.network.running.load(Ordering::SeqCst);
    let monitor = lab.start();
    monitor.add("9.9.9.9", Family::Auto);
    wait_for(&monitor, "đang đo", |_| running() == 1);
    let id = monitor.state().targets[0].row.id;
    monitor.set_paused(id, true);
    wait_for(&monitor, "đã dừng", |s| running() == 0 && s.targets[0].row.paused);
    drop(monitor);
    let monitor = lab.start();
    std::thread::sleep(Duration::from_millis(50));
    assert_eq!(running(), 0);
    monitor.set_paused(id, false);
    wait_for(&monitor, "đo tiếp", |s| running() == 1 && !s.targets[0].row.paused);
    monitor.set_interval(id, 1000);
    wait_for(&monitor, "nhịp mới", |s| {
        s.targets[0].row.interval_ms == 1000 && lab.network.intervals.lock().unwrap().last() == Some(&1000)
    });
}

#[test]
fn removed_target_is_gone_for_good() {
    let lab = Lab::new();
    lab.network.play(DEST, rounds(now_ms() - 60_000, &[(5, "1 2 D")]));
    let monitor = lab.start();
    monitor.add("9.9.9.9", Family::Auto);
    wait_for(&monitor, "đích", |s| s.targets.first().is_some_and(|t| t.recent.len() == 5));
    monitor.remove(1);
    wait_for(&monitor, "đã xoá", |s| s.targets.is_empty() && lab.network.running.load(Ordering::SeqCst) == 0);
    drop(monitor);
    let store = Store::open(&lab.path()).unwrap();
    assert!(store.targets().unwrap().is_empty());
    let mut left = 0;
    store.each_round(1, 0, now_ms(), |_| left += 1).unwrap();
    assert_eq!(left, 0);
}

#[test]
fn host_that_moved_starts_a_new_baseline() {
    let lab = Lab::new();
    let host = |addresses: Vec<IpAddr>| lab.network.hosts.lock().unwrap().insert("web.vn".into(), addresses);
    let start = now_ms() - 600_000;
    host(vec![DEST]);
    lab.network.play(DEST, rounds(start, &[(5, "1 2 D")]));
    let monitor = lab.start();
    monitor.add("web.vn", Family::Auto);
    wait_for(&monitor, "lần chạy đầu", |s| s.targets.first().is_some_and(|t| t.recent.len() == 5));
    drop(monitor);

    let moved = IpAddr::V4(Ipv4Addr::new(9, 9, 9, 10));
    host(vec![moved]);
    lab.network.play(moved, rounds(start + 300_000, &[(5, "1 7 D")]));
    let monitor = lab.start();
    wait_for(&monitor, "địa chỉ mới", |s| s.targets[0].row.addr == moved && s.targets[0].routes.len() == 2);
    assert!(monitor.state().targets[0].routes[1].baseline, "đích dời sang máy khác không phải là đổi đường");
    drop(monitor);

    // DNS trả nhiều địa chỉ theo thứ tự ngẫu nhiên; địa chỉ đang đo vẫn còn thì giữ nguyên.
    host(vec![DEST, moved]);
    let monitor = lab.start();
    std::thread::sleep(Duration::from_millis(50));
    assert_eq!(monitor.state().targets[0].row.addr, moved);
}

#[test]
fn one_name_is_followed_over_both_families() {
    let lab = Lab::new();
    let six = |n: u16| IpAddr::from([0x2001, 0xdb8, 0, 0, 0, 0, 0, n]);
    let host = |addresses: Vec<IpAddr>| lab.network.hosts.lock().unwrap().insert("web.vn".into(), addresses);
    let followed = |s: &State| s.targets.iter().map(|t| (t.row.name(), t.row.addr)).collect::<Vec<_>>();
    host(vec![DEST, six(1)]);
    let monitor = lab.start();
    monitor.add("web.vn", Family::Both);
    let both = |last| vec![("web.vn".to_owned(), DEST), ("web.vn (IPv6)".to_owned(), last)];
    wait_for(&monitor, "hai đích", |s| followed(s) == both(six(1)));
    drop(monitor);

    // Địa chỉ IPv6 đổi; đích IPv4 đứng trước trong DNS nhưng không được lấy thay.
    host(vec![DEST, six(2)]);
    let monitor = lab.start();
    wait_for(&monitor, "địa chỉ IPv6 mới", |s| followed(s) == both(six(2)));
    drop(monitor);

    host(vec![DEST]);
    let monitor = lab.start();
    std::thread::sleep(Duration::from_millis(50));
    assert_eq!(followed(&monitor.state()), both(six(2)), "tên máy thôi có IPv6 thì giữ nguyên địa chỉ đang đo");
    monitor.add("web.vn", Family::V6);
    wait_for(&monitor, "lời báo", |s| s.add_error.as_deref() == Some("“web.vn” không có địa chỉ IPv6."));
    monitor.add("2001:DB8::0009", Family::V4);
    wait_for(&monitor, "địa chỉ gõ thẳng", |s| followed(s).last() == Some(&("2001:db8::9".into(), six(9))));
}

#[test]
fn send_problem_is_shown_until_it_clears() {
    let lab = Lab::new();
    let start = now_ms() - 60_000;
    let failed = |i: Millis| Report { round: round(start + i * 1000, "* *"), send_error: Some("mạng ngắt".into()) };
    lab.network.rounds.lock().unwrap().insert(DEST, vec![failed(0), failed(1)]);
    let monitor = lab.start();
    monitor.add("9.9.9.9", Family::Auto);
    wait_for(&monitor, "lời báo", |s| s.targets.first().is_some_and(|t| t.problem.as_deref() == Some("mạng ngắt")));
    lab.network.play(DEST, rounds(start + 5000, &[(1, "1 D")]));
    wait_for(&monitor, "hết lỗi", |s| s.targets[0].problem.is_none() && s.targets[0].recent.len() == 3);
}

#[test]
fn names_on_an_old_route_can_be_asked_for() {
    let lab = Lab::new();
    let monitor = lab.start();
    monitor.ask_names(&route("1 2|3 *"));
    wait_for(&monitor, "tên máy", |s| s.names.get(&ip(1)) == Some(&Some("cong.nha".into())));
    assert!([2, 3].iter().all(|n| monitor.state().names.get(&ip(*n)) == Some(&None)), "ghi nhận là đã hỏi");
}

/// Số gói đã gửi và số gói mất của từng hop trong các vòng gần đây.
fn losses(monitor: &Monitor) -> Vec<(u32, u32)> {
    let stats = hop_stats(monitor.state().targets[0].recent.iter().map(Arc::as_ref));
    stats.iter().map(|hop| (hop.sent, hop.lost)).collect()
}

#[test]
fn known_hops_that_fall_silent_count_as_loss() {
    let lab = Lab::new();
    // Đích này chặn ping, nên phần đo không biết đường dài bao nhiêu và chỉ ghi tới hop cuối cùng có trả lời.
    lab.network.play(DEST, rounds(now_ms() - 60_000, &[(2, "1 2 3"), (1, "1"), (1, "")]));
    let monitor = lab.start();
    monitor.add("9.9.9.9", Family::Auto);
    wait_for(&monitor, "4 vòng", |s| s.targets.first().is_some_and(|t| t.recent.len() == 4));
    assert_eq!(losses(&monitor), [(4, 1), (4, 2), (4, 2)]);
}

#[test]
fn destination_already_down_at_start_counts_as_loss() {
    let lab = Lab::new();
    let start = now_ms() - 600_000;
    lab.network.play(DEST, rounds(start, &[(5, "1 2 D")]));
    let monitor = lab.start();
    monitor.add("9.9.9.9", Family::Auto);
    wait_for(&monitor, "lần chạy đầu", |s| s.targets.first().is_some_and(|t| t.recent.len() == 5));
    drop(monitor);
    lab.network.play(DEST, rounds(start + 300_000, &[(3, "1 2")]));
    let monitor = lab.start();
    wait_for(&monitor, "lần chạy sau", |s| s.targets[0].recent.len() == 8);
    assert_eq!(losses(&monitor), [(8, 0), (8, 0), (8, 3)]);
}

#[test]
fn names_are_asked_again_when_dns_comes_back() {
    let lab = Lab::new();
    lab.network.dns_down.store(true, Ordering::SeqCst);
    let monitor = lab.start();
    monitor.ask_names(&route("1"));
    wait_for(&monitor, "lần hỏi không được", |_| lab.network.unanswered.load(Ordering::SeqCst) > 0);
    lab.network.dns_down.store(false, Ordering::SeqCst);
    wait_for(&monitor, "tên máy", |s| s.names.get(&ip(1)) == Some(&Some("cong.nha".into())));
}

#[test]
fn probing_starts_once_the_machine_allows_it() {
    let lab = Lab::new();
    lab.network.forbidden.store(true, Ordering::SeqCst);
    let monitor = lab.start();
    monitor.add("9.9.9.9", Family::Auto);
    // Lệnh sửa chỉ có nghĩa trên Linux.
    let advice = if cfg!(target_os = "linux") { "sudo sysctl" } else { "Không đo được: " };
    wait_for(&monitor, "cách sửa", |s| {
        s.targets.first().and_then(|t| t.problem.as_deref()).is_some_and(|problem| problem.contains(advice))
    });
    lab.network.play(DEST, rounds(now_ms() - 60_000, &[(1, "1 D")]));
    lab.network.forbidden.store(false, Ordering::SeqCst);
    wait_for(&monitor, "tự đo lại", |s| s.targets[0].recent.len() == 1 && s.targets[0].problem.is_none());
}

#[test]
fn change_that_could_not_be_written_is_written_later() {
    let lab = Lab::new();
    let start = now_ms() - 60_000;
    lab.network.play(DEST, rounds(start, &[(10, "1 2 D")]));
    let monitor = lab.start();
    monitor.add("9.9.9.9", Family::Auto);
    wait_for(&monitor, "đường đầu tiên", |s| s.targets.first().is_some_and(|t| t.recent.len() == 10));

    let disk = rusqlite::Connection::open(lab.path()).unwrap();
    disk.execute_batch("ALTER TABLE routes RENAME TO hỏng").unwrap();
    lab.network.play(DEST, rounds(start + 10_000, &[(4, "1 7 D")]));
    wait_for(&monitor, "lời báo không ghi được", |s| s.targets[0].recent.len() == 14 && s.disk_error.is_some());
    disk.execute_batch("ALTER TABLE hỏng RENAME TO routes").unwrap();
    lab.network.play(DEST, rounds(start + 14_000, &[(4, "1 7 D")]));
    wait_for(&monitor, "các vòng sau", |s| s.targets[0].recent.len() == 18);
    drop(monitor);

    let saved = Store::open(&lab.path()).unwrap().routes(1).unwrap();
    let saved: Vec<_> = saved.iter().map(|row| (row.baseline, row.route.clone())).collect();
    assert_eq!(saved, [(true, route("1 2 D")), (false, route("1 7 D"))]);
}

#[test]
fn busy_disk_does_not_freeze_the_window() {
    let lab = Lab::new();
    let start = now_ms() - 60_000;
    lab.network.play(DEST, rounds(start, &[(10, "1 2 D")]));
    let monitor = lab.start();
    monitor.add("9.9.9.9", Family::Auto);
    wait_for(&monitor, "đường đầu tiên", |s| s.targets.first().is_some_and(|t| t.recent.len() == 10));

    let other = rusqlite::Connection::open(lab.path()).unwrap();
    other.execute_batch("BEGIN IMMEDIATE").unwrap();
    lab.network.play(DEST, rounds(start + 10_000, &[(5, "1 7 D")]));
    let locked = Instant::now();
    while locked.elapsed() < Duration::from_millis(500) {
        // Cửa sổ khoá trạng thái mỗi lần vẽ.
        let asked = Instant::now();
        drop(monitor.state());
        assert!(asked.elapsed() < Duration::from_millis(100), "cửa sổ đứng {:?}", asked.elapsed());
        std::thread::sleep(Duration::from_millis(5));
    }
    other.execute_batch("ROLLBACK").unwrap();
    wait_for(&monitor, "lần đổi đường", |s| s.targets[0].routes.len() == 2);
}

#[test]
fn old_detail_is_summarized_before_it_is_deleted() {
    let lab = Lab::new();
    let old = now_ms() - KEEP - 60 * MINUTE;
    let mut store = Store::open(&lab.path()).unwrap();
    let target = store.add_target("9.9.9.9", DEST, 2500).unwrap();
    let batch: Vec<_> = rounds(old, &[(120, "1 2 D")]).into_iter().map(|round| (target, Arc::new(round))).collect();
    store.add_rounds(&batch).unwrap();
    drop(lab.start());
    assert_eq!(store.oldest_round(target).unwrap(), None);
    let mut sent = 0;
    store.each_minute(target, 0, now_ms(), |minute| sent += minute.destination.bucket.sent).unwrap();
    assert_eq!(sent, 120);
}

#[test]
fn choices_survive_restart() {
    let lab = Lab::new();
    let monitor = lab.start();
    assert_eq!(monitor.state().settings.get("trang"), None);
    monitor.remember("trang", "một".into());
    monitor.remember("trang", "hai".into());
    drop(monitor);
    assert_eq!(lab.start().state().settings.get("trang").map(String::as_str), Some("hai"));
}

/// Các sự việc: loại, lúc bắt đầu và lúc hết tính bằng giây từ `start`, có bị cắt ngang không.
fn events(state: &State, start: Millis) -> Vec<(Topic, Millis, Option<Millis>, bool)> {
    let since = |at: Millis| (at - start) / 1000;
    state.events.iter().map(|event| (event.topic, since(event.first), event.last.map(since), event.cut)).collect()
}

/// Đích đã trả lời 5 lần từ `start`, rồi im `silent` lần.
fn silenced(lab: &Lab, start: Millis, silent: usize) -> Monitor {
    lab.network.play(DEST, rounds(start, &[(5, "1 2 D"), (silent, "1 2 *")]));
    let monitor = lab.start();
    monitor.add("9.9.9.9", Family::Auto);
    wait_for(&monitor, "các vòng đầu", |s| s.targets.first().is_some_and(|t| t.recent.len() == 5 + silent));
    monitor
}

#[test]
fn outage_is_written_and_closed() {
    let lab = Lab::new();
    let start = now_ms() - 60_000;
    let monitor = silenced(&lab, start, 4);
    wait_for(&monitor, "lần mất kết nối", |s| events(s, start) == [(Topic::Ping, 5, None, false)]);
    let saved = |id| Store::open(&lab.path()).unwrap().events(id, 0, now_ms()).unwrap();
    assert_eq!(saved(1), monitor.state().events.iter().cloned().collect::<Vec<_>>(), "ghi xuống đĩa ngay");
    lab.network.play(DEST, rounds(start + 9000, &[(1, "1 2 D"), (3, "1 2 *")]));
    let both = [(Topic::Ping, 5, Some(9), false), (Topic::Ping, 10, None, false)];
    wait_for(&monitor, "hai lần mất kết nối", |s| events(s, start) == both);
    assert_eq!(saved(1).len(), 2);
    monitor.remove(1);
    wait_for(&monitor, "đã xoá", |s| s.targets.is_empty() && s.events.iter().next().is_none());
    assert_eq!(saved(1), []);
}

#[test]
fn closing_during_an_outage_ends_it_there() {
    let lab = Lab::new();
    let start = now_ms() - 600_000;
    drop(silenced(&lab, start, 5));
    let monitor = lab.start();
    assert_eq!(events(&monitor.state(), start), [(Topic::Ping, 5, Some(9), true)]);
    // Vẫn chưa có lại: đó là sự việc mới, tính từ lúc theo dõi lại.
    lab.network.play(DEST, rounds(start + 300_000, &[(31, "1 2 *")]));
    let both = [(Topic::Ping, 5, Some(9), true), (Topic::Ping, 300, None, false)];
    wait_for(&monitor, "sự việc mới", |s| events(s, start) == both);
    assert_eq!(monitor.state().events.iter().map(|event| event.id).collect::<Vec<_>>(), [1, 2]);
}

#[test]
fn pausing_ends_the_outage_without_a_recovery() {
    let lab = Lab::new();
    let start = now_ms() - 60_000;
    let monitor = silenced(&lab, start, 6);
    monitor.set_paused(1, true);
    wait_for(&monitor, "đã dừng", |s| events(s, start) == [(Topic::Ping, 5, Some(10), true)]);
}

#[test]
fn target_that_never_answers_is_not_an_outage() {
    let lab = Lab::new();
    let start = now_ms() - 600_000;
    lab.network.play(DEST, rounds(start, &[(100, "1 2 *")]));
    let monitor = lab.start();
    monitor.add("9.9.9.9", Family::Auto);
    wait_for(&monitor, "100 vòng", |s| s.targets.first().is_some_and(|t| t.recent.len() == 100));
    drop(monitor);
    lab.network.play(DEST, rounds(start + 200_000, &[(100, "1 2 *")]));
    let monitor = lab.start();
    wait_for(&monitor, "thêm 100 vòng", |s| s.targets[0].recent.len() == 200);
    assert_eq!(events(&monitor.state(), start), []);
}

#[test]
fn route_change_is_an_event() {
    let lab = Lab::new();
    let start = now_ms() - 60_000;
    lab.network.play(DEST, rounds(start, &[(10, "1 2 D"), (10, "1 7 D")]));
    let monitor = lab.start();
    monitor.add("9.9.9.9", Family::Auto);
    wait_for(&monitor, "lần đổi đường", |s| events(s, start) == [(Topic::Route, 10, Some(10), false)]);
    let state = monitor.state();
    assert_eq!(state.events.iter().next().unwrap().route(), Some(state.targets[0].routes[1].id));
}

#[test]
fn events_wait_for_a_broken_disk() {
    let lab = Lab::new();
    let start = now_ms() - 60_000;
    let monitor = silenced(&lab, start, 0);
    let disk = rusqlite::Connection::open(lab.path()).unwrap();
    disk.execute_batch("ALTER TABLE events RENAME TO hỏng").unwrap();
    lab.network.play(DEST, rounds(start + 5000, &[(4, "1 2 *")]));
    wait_for(&monitor, "lời báo không ghi được", |s| events(s, start).len() == 1 && s.disk_error.is_some());
    disk.execute_batch("ALTER TABLE hỏng RENAME TO events").unwrap();
    lab.network.play(DEST, rounds(start + 9000, &[(1, "1 2 D")]));
    wait_for(&monitor, "đã hết", |s| events(s, start) == [(Topic::Ping, 5, Some(9), false)] && s.disk_error.is_none());
    assert_eq!(Store::open(&lab.path()).unwrap().recent_events(9).unwrap().len(), 1);
}

#[test]
fn removed_target_leaves_no_event_behind() {
    let lab = Lab::new();
    let start = now_ms() - 60_000;
    let monitor = silenced(&lab, start, 0);
    let disk = rusqlite::Connection::open(lab.path()).unwrap();
    disk.execute_batch("ALTER TABLE events RENAME TO hỏng").unwrap();
    lab.network.play(DEST, rounds(start + 5000, &[(4, "1 2 *")]));
    wait_for(&monitor, "sự việc chưa ghi được", |s| events(s, start).len() == 1 && s.disk_error.is_some());
    monitor.remove(1);
    wait_for(&monitor, "đã xoá", |s| s.targets.is_empty());
    disk.execute_batch("ALTER TABLE hỏng RENAME TO events").unwrap();
    drop(monitor);
    assert_eq!(Store::open(&lab.path()).unwrap().recent_events(9).unwrap(), []);
}

const WEB: Port = Port::Tcp(443);
const DNS: Port = Port::Udp(53);
const OPEN: Outcome = Outcome::Open { rtt_us: 900 };

/// Các sự việc: loại, nói thêm, đã hết chưa, có bị cắt ngang không.
fn topics(state: &State) -> Vec<(Topic, &str, bool, bool)> {
    state.events.iter().map(|event| (event.topic, event.detail.as_str(), event.last.is_some(), event.cut)).collect()
}

/// Đích đã có, cổng này đã nối được ít nhất một lần.
fn watching(lab: &Lab, port: Port) -> Monitor {
    lab.answer(port, OPEN);
    let monitor = lab.start();
    monitor.add("9.9.9.9", Family::Auto);
    monitor.add_port(1, port);
    wait_for(&monitor, "lần thử đầu", |s| s.targets.first().is_some_and(|t| t.ports.iter().any(|p| p.latest.is_some())));
    monitor
}

#[test]
fn port_outage_is_written_and_closed() {
    let lab = Lab::new();
    let monitor = watching(&lab, WEB);
    assert_eq!(monitor.state().targets[0].ports[0].latest.as_ref().unwrap().1, OPEN);
    lab.answer(WEB, Outcome::Refused);
    wait_for(&monitor, "cổng hỏng", |s| topics(s) == [(Topic::Port(WEB), "bị từ chối", false, false)]);
    let saved = || Store::open(&lab.path()).unwrap().recent_events(9).unwrap();
    assert_eq!(saved(), monitor.state().events.iter().cloned().collect::<Vec<_>>(), "ghi xuống đĩa ngay");
    wait_for(&monitor, "trạng thái cổng", |s| s.targets[0].ports[0].is_down);
    lab.answer(WEB, OPEN);
    wait_for(&monitor, "cổng có lại", |s| topics(s) == [(Topic::Port(WEB), "bị từ chối", true, false)]);
    wait_for(&monitor, "trạng thái cổng", |s| !s.targets[0].ports[0].is_down);
}

#[test]
fn ports_survive_restart() {
    let lab = Lab::new();
    let monitor = watching(&lab, DNS);
    monitor.add_port(1, WEB);
    monitor.add_port(1, DNS);
    let ports = |state: &State| state.targets[0].ports.iter().map(|known| (known.port, known.answers)).collect::<Vec<_>>();
    wait_for(&monitor, "hai cổng xếp theo thứ tự", |s| ports(s) == [(WEB, false), (DNS, true)]);
    drop(monitor);
    let monitor = lab.start();
    assert_eq!(ports(&monitor.state()), [(WEB, false), (DNS, true)], "nhớ cả việc cổng UDP từng trả lời");
    wait_for(&monitor, "thử lại cả hai", |s| s.targets[0].ports.iter().all(|known| known.latest.is_some()));
}

#[test]
fn pausing_a_target_pauses_its_ports() {
    let lab = Lab::new();
    let monitor = watching(&lab, WEB);
    lab.answer(WEB, Outcome::Silent);
    wait_for(&monitor, "cổng hỏng", |s| s.targets[0].ports[0].is_down);
    monitor.set_paused(1, true);
    let cut = [(Topic::Port(WEB), "không trả lời", true, true)];
    wait_for(&monitor, "đã dừng", |s| topics(s) == cut && s.targets[0].ports[0].latest.is_none() && !s.targets[0].ports[0].is_down);
    // Lần thử đang dở khi bị dừng vẫn chạy nốt.
    std::thread::sleep(Duration::from_millis(20));
    let before = lab.checks(WEB);
    std::thread::sleep(Duration::from_millis(50));
    assert_eq!(lab.checks(WEB), before);
    monitor.add_port(1, DNS);
    wait_for(&monitor, "cổng thêm lúc đang dừng", |s| s.targets[0].ports.len() == 2);
    monitor.set_paused(1, false);
    wait_for(&monitor, "thử lại cả hai", |s| s.targets[0].ports.iter().all(|known| known.latest.is_some()));
}

#[test]
fn removed_port_is_forgotten() {
    let lab = Lab::new();
    let monitor = watching(&lab, WEB);
    monitor.add_port(1, DNS);
    lab.answer(WEB, Outcome::Refused);
    wait_for(&monitor, "cổng hỏng", |s| s.targets[0].ports[0].is_down);
    monitor.remove_port(1, WEB);
    let cut = [(Topic::Port(WEB), "bị từ chối", true, true)];
    wait_for(&monitor, "đã bỏ", |s| topics(s) == cut && s.targets[0].ports.len() == 1);
    std::thread::sleep(Duration::from_millis(20));
    let before = (lab.checks(WEB), lab.checks(DNS));
    wait_for(&monitor, "cổng kia vẫn được thử", |_| lab.checks(DNS) > before.1 + 2);
    assert_eq!(lab.checks(WEB), before.0);
    drop(monitor);
    assert_eq!(Store::open(&lab.path()).unwrap().ports(1).unwrap(), [(DNS, false)]);
}

#[test]
fn removing_a_target_removes_its_ports() {
    let lab = Lab::new();
    let monitor = watching(&lab, WEB);
    monitor.remove(1);
    wait_for(&monitor, "đã xoá", |s| s.targets.is_empty());
    drop(monitor);
    assert_eq!(Store::open(&lab.path()).unwrap().ports(1).unwrap(), []);
}

#[test]
fn doubtful_port_is_checked_sooner() {
    let lab = Lab::new();
    let long = Duration::from_secs(3600);
    let monitor = lab.start_at(Pace { names: long, socket: long, port: long, suspect: Duration::from_millis(1), ..lab.pace() });
    lab.answer(WEB, OPEN);
    lab.answer(Port::Tcp(80), Outcome::Refused);
    monitor.add("9.9.9.9", Family::Auto);
    monitor.add_port(1, WEB);
    monitor.add_port(1, Port::Tcp(80));
    wait_for(&monitor, "cổng đáng ngờ được thử dồn", |_| lab.checks(Port::Tcp(80)) >= 10);
    assert_eq!(lab.checks(WEB), 1, "cổng đang tốt thì đợi hết nhịp");
}

#[test]
fn rules_survive_restart() {
    let lab = Lab::new();
    let monitor = lab.start();
    monitor.add("9.9.9.9", Family::Auto);
    wait_for(&monitor, "đích", |s| s.targets.len() == 1);
    assert_eq!(monitor.state().targets[0].rules, Rules::default());
    let rules = Rules { down: false, route: true, slow: Limit { on: true, value: 80 }, loss: Limit { on: false, value: 25 } };
    monitor.set_rules(1, rules);
    wait_for(&monitor, "quy tắc mới", |s| s.targets[0].rules == rules);
    drop(monitor);
    assert_eq!(lab.start().state().targets[0].rules, rules);
    Store::open(&lab.path()).unwrap().remove_target(1).unwrap();
    assert_eq!(Store::open(&lab.path()).unwrap().rules(1).unwrap(), Rules::default(), "xoá đích thì quên");
}

#[test]
fn slow_target_is_noticed_with_the_rules_it_has() {
    let lab = Lab::new();
    let start = now_ms() - 600_000;
    let slow = |value| Rules { slow: Limit { on: true, value }, ..Rules::default() };
    lab.network.play(DEST, rounds(start, &[(20, "1 2 D")]));
    let monitor = lab.start();
    monitor.add("9.9.9.9", Family::Auto);
    wait_for(&monitor, "các vòng đầu", |s| s.targets.first().is_some_and(|t| t.recent.len() == 20));
    assert_eq!(events(&monitor.state(), start), [], "chưa đặt mức");
    monitor.set_rules(1, slow(5));
    wait_for(&monitor, "quy tắc mới", |s| s.targets[0].rules.slow.on);
    lab.network.play(DEST, rounds(start + 20_000, &[(20, "1 2 D")]));
    wait_for(&monitor, "độ trễ quá mức", |s| events(s, start) == [(Topic::Slow, 29, None, false)]);
    monitor.set_rules(1, Rules::default());
    wait_for(&monitor, "thôi xét", |s| events(s, start) == [(Topic::Slow, 29, Some(39), true)]);
    monitor.set_rules(1, slow(5));
    drop(monitor);

    lab.network.play(DEST, rounds(start + 300_000, &[(10, "1 2 D")]));
    let monitor = lab.start();
    wait_for(&monitor, "vẫn xét sau khi mở lại", |s| events(s, start).get(1) == Some(&(Topic::Slow, 309, None, false)));
}
