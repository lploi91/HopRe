//! Soạn những gì các lệnh in ra.

use super::table::{Paint, Side, Table, Tone, plain};
use crate::alert::{Limit, Topic};
use crate::format::{self, MINUTE, capitalized};
use crate::health::{Health, outlet_standing, port_words, standing};
use crate::history::{Comparison, effect};
use crate::model::Millis;
use crate::monitor::{State, Target};
use crate::route::diff::{RowKind, difference};
use crate::send::{Channel, Service};
use crate::stats::{HopStats, carried_loss, hop_stats};
use crate::store::RouteRow;
use crate::{tr, trf};
use std::collections::HashMap;
use std::fmt::Write;
use std::net::IpAddr;

/// Mất gói và độ trễ trung bình tính trong chừng này, như trang tổng quan của bản có cửa sổ.
const SPAN: Millis = 10 * MINUTE;

type Names = HashMap<IpAddr, Option<String>>;

fn tone(health: &Health) -> Tone {
    match health {
        Health::Good => Tone::Good,
        Health::Lossy { .. } => Tone::Warning,
        Health::Down { .. } | Health::Stuck(_) => Tone::Bad,
        Health::Paused | Health::Starting | Health::Mute => Tone::Muted,
    }
}

/// Số liệu gần đây của đường đang dùng, và lúc bắt đầu tính.
fn recent_stats(target: &Target, now: Millis) -> (Millis, Vec<HopStats>) {
    let from = target.routes.last().map_or(0, |row| row.first).max(now - SPAN);
    (from, hop_stats(target.recent.iter().filter(|round| round.at >= from).map(|round| &**round)))
}

fn changes(target: &Target) -> impl DoubleEndedIterator<Item = &RouteRow> {
    // Đường khởi đầu của một địa chỉ thì không tính là đổi đường.
    target.routes.iter().skip(1).filter(|row| !row.baseline)
}

pub fn list(state: &State, now: Millis, paint: Paint) -> String {
    if state.targets.is_empty() {
        return tr!(
            "Chưa theo dõi đích nào. Thêm bằng: hopre-cli add vnexpress.net\n",
            "No targets yet. Add one with: hopre-cli add example.com\n"
        )
        .to_owned()
            + &troubles(state, paint);
    }
    let columns = [
        (tr!("ĐÍCH", "TARGET"), Side::Left),
        (tr!("ĐỊA CHỈ", "ADDRESS"), Side::Left),
        (tr!("TRẠNG THÁI", "STATUS"), Side::Left),
        (tr!("HIỆN TẠI", "LATEST"), Side::Right),
        (tr!("MẤT GÓI", "LOSS"), Side::Right),
        (tr!("ĐỔI ĐƯỜNG", "CHANGES"), Side::Right),
    ];
    let mut table = Table::new(&columns);
    let mut notes = String::new();
    for target in &state.targets {
        let (health, mut words) = standing(target, now);
        if let Health::Stuck(reason) = health {
            // Lý do thường dài cả câu, có khi kèm cách sửa.
            let _ = writeln!(notes, "{}", paint.dye(Tone::Bad, &format!("{}: {}", plain(&target.row.name()), plain(reason))));
            words = tr!("Không gửi được ping", "Cannot send pings").into();
        }
        let sent = target.recent.iter().filter(|round| round.at >= now - SPAN);
        let (all, lost) = sent.fold((0u32, 0u32), |(all, lost), round| (all + 1, lost + u32::from(round.destination_rtt().is_none())));
        let latest = target.recent.back().filter(|_| !target.row.paused).and_then(|round| round.destination_rtt());
        let loss = if all == 0 { "–".into() } else { format::percent(lost as f32 / all as f32) };
        table.row([
            (target.row.name(), Tone::Strong),
            (target.row.addr.to_string(), Tone::Plain),
            (words, tone(&health)),
            (latest.map_or("–".into(), |us| format!("{} ms", format::ms(us))), Tone::Plain),
            (loss, if lost > 0 { Tone::Warning } else { Tone::Plain }),
            (changes(target).count().to_string(), Tone::Plain),
        ]);
    }
    table.render(paint) + &notes + &troubles(state, paint)
}

/// Những trục trặc của chính chương trình.
fn troubles(state: &State, paint: Paint) -> String {
    let known = [&state.disk_error, &state.book_error];
    known.into_iter().flatten().map(|error| paint.dye(Tone::Bad, &plain(error)) + "\n").collect()
}

pub fn target(state: &State, target: &Target, now: Millis, paint: Paint) -> String {
    let (health, words) = standing(target, now);
    let (name, addr) = (plain(&target.row.name()), target.row.addr.to_string());
    let mut out = paint.dye(Tone::Strong, &name);
    if name != addr {
        let _ = write!(out, "  {addr}");
    }
    let interval = format::seconds(target.row.interval_ms);
    let _ = writeln!(out, "{}", trf!("  {}  đo mỗi {interval} giây", "  {}  every {interval} s", paint.dye(tone(&health), &plain(&words))));
    let Some(current) = target.routes.last() else { return out + &ports(target, paint) };

    let (from, stats) = recent_stats(target, now);
    let _ = writeln!(out, "{}\n", paint.dye(Tone::Muted, &trf!("Số liệu tính từ {}", "Data since {}", format::moment(from, now))));
    let columns = [
        ("HOP", Side::Right),
        (tr!("ĐỊA CHỈ", "ADDRESS"), Side::Left),
        (tr!("TÊN MÁY", "HOST NAME"), Side::Left),
        (tr!("MẤT GÓI", "LOSS"), Side::Right),
        (tr!("HIỆN TẠI", "LATEST"), Side::Right),
        (tr!("TB", "AVG"), Side::Right),
        (tr!("THẤP", "MIN"), Side::Right),
        (tr!("CAO", "MAX"), Side::Right),
        ("JITTER", Side::Right),
    ];
    let mut table = Table::new(&columns);
    table.yielding(2, 0);
    let (carried, route) = (carried_loss(&stats), &current.route);
    for (index, hop) in route.hops.iter().enumerate() {
        let stats = stats.get(index).copied().unwrap_or_default();
        let is_destination = route.reached && index + 1 == route.hops.len();
        let ms = |us| (format::ms_or_dash(us), Tone::Plain);
        // Hop đứng giữa mà bớt trả lời ping thì đường truyền vẫn tốt; chỉ phần mất kéo tới tận đích mới là mất thật.
        let is_real = carried.get(index).is_some_and(|loss| *loss > 0.0);
        let loss_tone = if is_real { Tone::Bad } else { Tone::Muted };
        let loss = if hop.addr.is_none() || stats.sent == 0 { "–".into() } else { format::percent(stats.loss()) };
        table.row([
            ((index + 1).to_string(), Tone::Plain),
            hop.addr.map_or((tr!("không trả lời", "no reply").into(), Tone::Muted), |addr| {
                (addr.to_string(), if is_destination { Tone::Strong } else { Tone::Plain })
            }),
            (hop_name(&state.names, hop.addr), Tone::Muted),
            (loss, loss_tone),
            ms(stats.last_us),
            ms(stats.avg_us),
            ms(stats.min_us),
            ms(stats.max_us),
            ms(stats.jitter_us),
        ]);
    }
    out += &table.render(paint);
    out += &ports(target, paint);
    let count = changes(target).count();
    let told = match changes(target).next_back() {
        None => tr!("Chưa thấy đổi đường.", "No route changes seen yet.").into(),
        Some(last) => {
            let when = format::moment(last.first, now);
            trf!(
                "Đã đổi đường {count} lần, gần nhất lúc {when}. Xem bằng: hopre-cli changes {}",
                "Route changes: {count}, latest {when}. See: hopre-cli changes {}",
                target.row.host
            )
        }
    };
    let _ = writeln!(out, "\n{}", plain(&told));
    out
}

fn hop_name(names: &Names, addr: Option<IpAddr>) -> String {
    addr.and_then(|addr| names.get(&addr).cloned().flatten()).unwrap_or_default()
}

fn ports(target: &Target, paint: Paint) -> String {
    let line = |known: &crate::monitor::PortState| {
        let text = trf!("Cổng {} {}\n", "Port {} {}\n", known.port, plain(&port_words(known)));
        paint.dye(if known.is_down { Tone::Bad } else { Tone::Plain }, text.trim_end()) + "\n"
    };
    let lines: String = target.ports.iter().map(line).collect();
    if lines.is_empty() { lines } else { format!("\n{lines}") }
}

/// Mã của lần đổi đường thứ `nth`, đếm từ lần gần nhất.
pub fn change(target: &Target, nth: usize) -> Option<i64> {
    changes(target).rev().nth(nth.checked_sub(1)?).map(|row| row.id)
}

/// Danh sách các lần đổi đường, rồi hai đường của lần thứ `nth` đặt cạnh nhau.
pub fn route_changes(target: &Target, nth: usize, comparison: &Comparison, names: &Names, now: Millis, paint: Paint) -> String {
    /// Danh sách dài thì chỉ hiện chừng này lần, cùng lần đang xem.
    const MOST: usize = 10;
    let mut table = Table::new(&[(tr!("LẦN", "NO."), Side::Right), (tr!("LÚC", "TIME"), Side::Left), ("", Side::Left)]);
    let total = changes(target).count();
    for (index, row) in changes(target).rev().enumerate().filter(|(index, _)| *index < MOST || index + 1 == nth) {
        let tone = if index + 1 == nth { Tone::Strong } else { Tone::Plain };
        let told = target.change(row.id).unwrap_or_default();
        table.row([((index + 1).to_string(), tone), (format::moment(row.first, now), tone), (told, tone)]);
    }
    let mut out = table.render(paint);
    if total > MOST {
        let _ = writeln!(
            out,
            "{}",
            paint.dye(
                Tone::Muted,
                &trf!(
                    "Có tất cả {total} lần. Xem lần khác bằng: hopre-cli changes {} SỐ",
                    "{total} changes in all. See another one with: hopre-cli changes {} NUMBER",
                    plain(&target.row.host)
                )
            )
        );
    }
    let Comparison { a, b, rows } = comparison;
    let _ = write!(out, "\n{}. ", paint.dye(Tone::Strong, &difference(&a.route, &b.route, rows)));
    let _ = writeln!(
        out,
        "{}\n",
        effect(comparison).unwrap_or_else(|| tr!(
            "Chưa đủ số đo ở cả hai phía để so sánh độ trễ.",
            "Not enough measurements on both sides to compare latency."
        )
        .into())
    );

    let columns = [
        ("HOP", Side::Right),
        (tr!("TRƯỚC", "BEFORE"), Side::Left),
        ("", Side::Left),
        ("HOP", Side::Right),
        (tr!("SAU", "AFTER"), Side::Left),
        (tr!("MẤT TRƯỚC", "LOSS BEFORE"), Side::Right),
        (tr!("MẤT SAU", "LOSS AFTER"), Side::Right),
        (tr!("MS TRƯỚC", "MS BEFORE"), Side::Right),
        (tr!("MS SAU", "MS AFTER"), Side::Right),
    ];
    let mut table = Table::new(&columns);
    // Tên máy bớt được, địa chỉ thì không.
    let longest = |side: &crate::history::Side| side.route.hops.iter().filter_map(|hop| hop.addr).map(|addr| addr.to_string().len()).max();
    table.yielding(1, longest(a).unwrap_or(0));
    table.yielding(4, longest(b).unwrap_or(0));
    for row in rows {
        let (mark, tone) = match row.kind {
            RowKind::Same => ("", Tone::Plain),
            RowKind::Changed => (tr!("đổi", "changed"), Tone::Warning),
            RowKind::Added => (tr!("thêm", "added"), Tone::Warning),
            RowKind::Removed => (tr!("bớt", "removed"), Tone::Warning),
            RowKind::Unknown => ("?", Tone::Muted),
        };
        let number = |index: Option<usize>| (index.map_or(String::new(), |index| (index + 1).to_string()), Tone::Plain);
        let hop = |side: &crate::history::Side, index: Option<usize>| {
            let Some(index) = index else { return (String::new(), tone) };
            let Some(addr) = side.route.addr(index) else { return (tr!("không trả lời", "no reply").into(), Tone::Muted) };
            let name = hop_name(names, Some(addr));
            // Tên chỉ cần ở chỗ khác nhau, để biết đường đã sang nhà mạng nào.
            let told = if row.kind == RowKind::Same || name.is_empty() { addr.to_string() } else { format!("{addr} ({name})") };
            (told, tone)
        };
        let stats = |side: &crate::history::Side, index: Option<usize>| {
            index
                .filter(|index| side.route.addr(*index).is_some())
                .and_then(|index| side.stats.get(index).copied())
                .filter(|stats| stats.sent > 0)
        };
        let loss = |stats: Option<HopStats>| (stats.map_or("–".into(), |stats| format::percent(stats.loss())), Tone::Plain);
        let ms = |stats: Option<HopStats>| (format::ms_or_dash(stats.and_then(|stats| stats.avg_us)), Tone::Plain);
        let (before, after) = (stats(a, row.old), stats(b, row.new));
        table.row([
            number(row.old),
            hop(a, row.old),
            (mark.into(), tone),
            number(row.new),
            hop(b, row.new),
            loss(before),
            loss(after),
            ms(before),
            ms(after),
        ]);
    }
    out + &table.render(paint)
}

/// Nhật ký, mới nhất ở dưới như mọi nhật ký trong terminal.
pub fn events(state: &State, most: usize, now: Millis, paint: Paint) -> String {
    let mut told: Vec<_> = state.events.iter().rev().filter_map(|event| Some((event, state.target(event.target)?))).take(most).collect();
    told.reverse();
    if told.is_empty() {
        return tr!("Chưa có sự việc nào.\n", "No events yet.\n").into();
    }
    let mut table = Table::new(&[
        (tr!("LÚC", "TIME"), Side::Left),
        (tr!("ĐÍCH", "TARGET"), Side::Left),
        (tr!("SỰ VIỆC", "EVENT"), Side::Left),
        ("", Side::Left),
    ]);
    for (event, target) in told {
        let change = event.route().and_then(|route| target.change(route));
        let tone = match event.topic {
            _ if event.last.is_none() => Tone::Bad,
            Topic::Route => Tone::Warning,
            _ => Tone::Plain,
        };
        table.row([
            (format::moment(event.first, now), Tone::Plain),
            (target.row.name(), Tone::Strong),
            (capitalized(&event.words(change.as_deref())), tone),
            (event.length(now).unwrap_or_default(), Tone::Muted),
        ]);
    }
    table.render(paint)
}

pub fn rules(target: &Target, paint: Paint) -> String {
    let on = |on: bool| if on { (tr!("bật", "on").to_owned(), Tone::Good) } else { (tr!("tắt", "off").to_owned(), Tone::Muted) };
    let rules = &target.rules;
    let mut table = Table::new(&[(tr!("TÊN", "NAME"), Side::Left), ("", Side::Left), (tr!("BÁO KHI", "ALERT WHEN"), Side::Left)]);
    let mut add = |name: &str, state: (String, Tone), told: String| table.row([(name.into(), Tone::Strong), state, (told, Tone::Plain)]);
    let Limit { value: slow, .. } = rules.slow;
    let Limit { value: loss, .. } = rules.loss;
    add("down", on(rules.down), tr!("đích mất kết nối", "the target is down").into());
    add("route", on(rules.route), tr!("đường đi thay đổi", "the route changes").into());
    add("slow", on(rules.slow.on), trf!("độ trễ trung bình một phút quá {slow} ms", "one-minute average latency is over {slow} ms"));
    add("loss", on(rules.loss.on), trf!("mất gói trong 5 phút quá {loss}%", "packet loss in 5 minutes is over {loss}%"));
    for known in &target.ports {
        add(&known.port.code(), on(true), trf!("cổng hỏng. Lần thử gần nhất: {}", "the port fails. Latest check: {}", port_words(known)));
    }
    format!("{}\n{}", paint.dye(Tone::Strong, &plain(&target.row.name())), table.render(paint))
}

pub fn bots(state: &State, now: Millis, paint: Paint) -> String {
    let mut out = String::new();
    for service in Service::ALL {
        let channel = Channel::Bot(service);
        let (is_problem, words) = outlet_standing(channel, state.outlet(channel), now);
        let words = paint.dye(if is_problem { Tone::Bad } else { Tone::Plain }, &plain(&words));
        let _ = writeln!(out, "{:<10}{words}", service.to_string());
    }
    if state.outlets.iter().all(|outlet| outlet.link.is_none()) {
        out += tr!("Nối bằng: hopre-cli bot link telegram\n", "Connect one with: hopre-cli bot link telegram\n");
    }
    out + &troubles(state, paint)
}

/// Tình trạng gọn trong một câu, sau khi thêm đích.
pub fn added(target: &Target) -> String {
    trf!("Đang theo dõi {} ({}).\n", "Now monitoring {} ({}).\n", plain(&target.row.name()), target.row.addr)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::alert::{EventRow, Log};
    use crate::history::{Pick, compare};
    use crate::lang::testing::in_english;
    use crate::model::Port;
    use crate::monitor::PortState;
    use crate::net::port::Outcome;
    use crate::route::testing::{DEST, ip, round, route};
    use crate::store::{Store, TargetRow};
    use std::sync::Arc;

    const NOW: Millis = 1_798_600_000_000;
    const BARE: Paint = Paint { has_colour: false, width: None };

    /// Đi qua "1 2 D" trong 5 phút, rồi "1 7 8 D" thêm 5 phút nữa, 10 giây một vòng.
    fn moved() -> Target {
        let row = TargetRow { id: 1, host: "a.vn".into(), addr: DEST, interval_ms: 2500, paused: false };
        let (start, middle) = (NOW - 10 * MINUTE + 1000, NOW - 5 * MINUTE + 1000);
        let text = |at: Millis| if at < middle { "1 2 D" } else { "1 7 8 D" };
        let recent = (start..NOW).step_by(10_000).map(|at| Arc::new(round(at, text(at)))).collect();
        let routes = vec![
            RouteRow { id: 1, first: start, last: middle - 1, baseline: true, route: route("1 2 D") },
            RouteRow { id: 2, first: middle, last: NOW, baseline: false, route: route("1 7 8 D") },
        ];
        Target { row, recent, routes, rules: Default::default(), ports: Vec::new(), problem: None }
    }

    fn state(targets: Vec<Target>) -> State {
        let names = HashMap::from([(ip(1), Some("cong.nha".into())), (ip(7), Some("moi.vn".into())), (ip(2), None)]);
        State { targets, names, ..State::default() }
    }

    #[test]
    fn list_shows_every_target() {
        let mut silent = moved();
        (silent.row.host, silent.row.paused) = ("b.vn".into(), true);
        let mut stuck = moved();
        (stuck.row.host, stuck.problem) = ("c.vn".into(), Some("Tường lửa đang chặn.".into()));
        let text = list(&state(vec![moved(), silent, stuck]), NOW, BARE);
        let lines: Vec<_> = text.lines().collect();
        assert!(lines[0].starts_with("ĐÍCH  ĐỊA CHỈ  TRẠNG THÁI"), "{text}");
        assert!(lines[1].starts_with("a.vn  9.9.9.9  Ổn định") && lines[1].ends_with('1'), "{text}");
        assert!(lines[2].contains("Đang tạm dừng") && lines[2].contains(" – "), "đích tạm dừng không có số hiện tại: {text}");
        assert!(lines[3].contains("Không gửi được ping"), "{text}");
        assert_eq!(lines[4], "c.vn: Tường lửa đang chặn.");
        assert!(list(&State::default(), NOW, BARE).contains("hopre-cli add"));
    }

    #[test]
    fn hops_belong_to_the_current_route() {
        let mut target = moved();
        target.ports = vec![PortState { port: Port::Tcp(443), latest: Some((NOW, Outcome::Refused)), is_down: true, answers: false }];
        let state = state(vec![target]);
        let text = super::target(&state, &state.targets[0], NOW, BARE);
        let hops: Vec<Vec<_>> = text.lines().skip(4).take(4).map(|line| line.split_whitespace().take(4).collect()).collect();
        assert_eq!(hops[0], ["1", "10.0.0.1", "cong.nha", "0%"], "{text}");
        assert_eq!(hops[1][..3], ["2", "10.0.0.7", "moi.vn"]);
        assert_eq!(hops[3][..2], ["4", "9.9.9.9"]);
        assert!(!text.contains("10.0.0.2"), "hop của đường cũ: {text}");
        assert!(text.contains("Cổng TCP 443 bị từ chối"), "{text}");
        assert!(text.contains("Đã đổi đường 1 lần"), "{text}");
        assert!(text.contains("hopre-cli changes a.vn"), "{text}");
    }

    #[test]
    fn new_target_has_no_table_yet() {
        let mut target = moved();
        target.routes.clear();
        target.recent.clear();
        let state = state(vec![target]);
        let text = super::target(&state, &state.targets[0], NOW, BARE);
        assert_eq!(text, "a.vn  9.9.9.9  Đang đo vòng đầu tiên  đo mỗi 2,5 giây\n");
    }

    #[test]
    fn two_routes_stand_side_by_side() {
        let (target, dir) = (moved(), tempfile::tempdir().unwrap());
        let mut store = Store::open(&dir.path().join("history.db")).unwrap();
        let id = store.add_target("a.vn", DEST, 2500).unwrap();
        store.add_rounds(&target.recent.iter().map(|round| (id, round.clone())).collect::<Vec<_>>()).unwrap();
        for row in &target.routes {
            store.add_route(id, row.first, row.last, row.baseline, &row.route).unwrap();
        }
        assert_eq!((change(&target, 1), change(&target, 2), change(&target, 0)), (Some(2), None, None));
        let comparison = compare(&store, id, Pick::Change(2)).unwrap().unwrap();
        let text = route_changes(&target, 1, &comparison, &state(Vec::new()).names, NOW, BARE);
        let lines: Vec<_> = text.lines().collect();
        assert!(lines[1].contains("Khác ở hop 2–3, dài hơn 1 hop"), "{text}");
        assert!(lines[3].starts_with("Khác ở hop 2–3, dài hơn 1 hop. Độ trễ"), "{text}");
        let words = |line: usize| lines[line].split_whitespace().collect::<Vec<_>>();
        assert_eq!(words(6)[..4], ["1", "10.0.0.1", "1", "10.0.0.1"], "{text}");
        assert_eq!(words(7)[..6], ["2", "10.0.0.2", "đổi", "2", "10.0.0.7", "(moi.vn)"], "{text}");
        assert_eq!(words(8)[..3], ["thêm", "3", "10.0.0.8"], "{text}");
    }

    #[test]
    fn log_reads_downwards() {
        let event = |id, topic, last, detail: &str| EventRow {
            id,
            target: 1,
            topic,
            first: NOW - 60_000 + id,
            last,
            cut: false,
            detail: detail.into(),
        };
        let log = vec![
            event(1, Topic::Slow, Some(NOW - 30_000), "quá 150 ms"),
            event(2, Topic::Route, Some(NOW - 60_000), "2"),
            event(3, Topic::Ping, None, ""),
        ];
        let state = State { events: Log::new(log, 3), ..state(vec![moved()]) };
        let text = events(&state, 2, NOW, BARE);
        let lines: Vec<_> = text.lines().collect();
        assert_eq!(lines.len(), 3, "{text}");
        assert!(lines[1].contains("Đổi đường. Khác ở hop 2–3"), "{text}");
        assert!(lines[2].contains("Mất kết nối") && lines[2].contains("đang xảy ra"), "{text}");
        assert_eq!(events(&State::default(), 9, NOW, BARE), "Chưa có sự việc nào.\n");
    }

    #[test]
    fn rules_are_listed_by_their_names() {
        let mut target = moved();
        target.rules.slow = Limit { on: true, value: 80 };
        target.ports = vec![PortState { port: Port::Udp(53), latest: None, is_down: false, answers: false }];
        let text = rules(&target, BARE);
        let lines: Vec<_> = text.lines().map(|line| line.split_whitespace().collect::<Vec<_>>().join(" ")).collect();
        assert_eq!(
            lines[2..5],
            ["down bật đích mất kết nối", "route bật đường đi thay đổi", "slow bật độ trễ trung bình một phút quá 80 ms"]
        );
        assert_eq!(lines[5], "loss tắt mất gói trong 5 phút quá 10%");
        assert_eq!(lines[6], "udp:53 bật cổng hỏng. Lần thử gần nhất: chưa thử");
    }

    /// Mọi bảng, viết bằng tiếng Anh.
    #[test]
    fn everything_can_be_said_in_english() {
        let port = PortState { port: Port::Tcp(443), latest: Some((NOW, Outcome::Refused)), is_down: true, answers: false };
        let silent = Target { ports: vec![port], ..moved() };
        let state = state(vec![silent]);
        let target = &state.targets[0];
        let mut log = Log::new(Vec::new(), 0);
        for (topic, detail) in [(Topic::Ping, ""), (Topic::Port(Port::Tcp(443)), "bị từ chối"), (Topic::Slow, "312,4 ms, quá mức 150 ms")]
        {
            log.note(1, crate::alert::News::Started { topic, first: NOW - MINUTE, detail: detail.into() });
        }
        let events_state = State { targets: vec![moved()], events: log, ..State::default() };
        let told = in_english(&[], || {
            [
                list(&state, NOW, BARE),
                list(&State::default(), NOW, BARE),
                super::target(&state, target, NOW, BARE),
                rules(target, BARE),
                bots(&state, NOW, BARE),
                events(&events_state, 9, NOW, BARE),
                events(&State::default(), 9, NOW, BARE),
                added(target),
            ]
            .concat()
        });
        for text in [
            "TARGET  ADDRESS  STATUS",
            "every 2.5 s",
            "Port TCP 443 refused the connection",
            "Average latency 312.4 ms, over the 150 ms limit",
        ] {
            assert!(told.contains(text), "thiếu “{text}”:\n{told}");
        }
    }
}
