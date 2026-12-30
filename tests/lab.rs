//! Đổi đường thật, bằng gói tin thật, trong một mạng ảo.
//!
//! Đặt `LAB_WATCHER` là một chương trình khác thì nó được chạy trong mạng ảo thay cho tệp test này. Nhờ vậy thử được
//! cả bản Windows: dựng `cargo test --no-run --test lab --target x86_64-pc-windows-gnu`, rồi cho `LAB_WATCHER` là một
//! kịch bản gọi Wine với tệp `.exe` đó. Mỗi kịch bản mạng cần một `WINEPREFIX` riêng.

use hopre::model::{HopResult, Port, ReplyKind, now_ms};
use hopre::net::port::{Outcome, check};
use hopre::net::socket::IcmpSocket;
use hopre::net::{Control, probe};
use hopre::route::tracker::{Observed, Tracker};
use std::net::{IpAddr, Ipv4Addr, Ipv6Addr, TcpListener, UdpSocket};
use std::process::Command;
use std::thread::sleep;
use std::time::Duration;

/// Chạy bên trong mạng ảo; `lab.sh` gọi lại chính tệp test này.
#[test]
#[ignore = "các test khác gọi nó từ bên trong mạng ảo"]
fn watch() {
    let Ok(target) = std::env::var("LAB_TARGET") else { return };
    let target: IpAddr = target.parse().unwrap();

    // Không đọc gì giữa các lần gửi, nên lỗi ICMP về gói trước luôn đang nằm chờ trong socket.
    let socket = IcmpSocket::open(target).unwrap();
    let pause = || sleep(Duration::from_millis(10));
    let sent = (1..=5).filter(|seq| (socket.send(1, *seq).is_ok(), pause()).0).count();
    let mut got = Vec::new();
    socket.receive(Duration::ZERO, &mut got).unwrap();
    println!("PENDING {sent} {}", got.len());

    let mut tracker = Tracker::new(target, None);
    probe(target, &Control::new(200), &mut |report| {
        let symbol = |hop: &HopResult| match hop {
            HopResult::Lost => '*',
            HopResult::Reply { kind: ReplyKind::Unreachable, .. } => '!',
            HopResult::Reply { rtt_us, .. } if *rtt_us > 50_000 => 'c',
            HopResult::Reply { .. } => '.',
        };
        let hops: String = report.round.hops.iter().map(symbol).collect();
        println!("ROUND {} {hops} {}", report.round.at, report.send_error.as_deref().unwrap_or("-"));
        let before = tracker.route().cloned();
        if let Observed::Changed { at } = tracker.observe(&report.round) {
            println!("CHANGE {at} {} > {}", before.unwrap().encode(), tracker.route().unwrap().encode());
        }
    })
    .unwrap();
}

const PORTS: [Port; 2] = [Port::Tcp(4430), Port::Udp(5300)];

/// Thử hai cổng của đích liên tục, chạy bên trong mạng ảo.
#[test]
#[ignore = "các test khác gọi nó từ bên trong mạng ảo"]
fn watch_ports() {
    let Ok(target) = std::env::var("LAB_TARGET") else { return };
    let target: IpAddr = target.parse().unwrap();
    loop {
        for port in PORTS {
            let at = now_ms();
            // Đủ ngắn để mỗi chặng 1 giây luôn có ít nhất hai lần thử mỗi cổng, kể cả khi cả hai cổng đều im lặng.
            let outcome = match check(target, port, Duration::from_millis(200)) {
                Outcome::Open { rtt_us } if rtt_us < 100_000 => "duoc".into(),
                other => format!("{other:?}"),
            };
            println!("PORT {at} {} {outcome}", port.code());
        }
        sleep(Duration::from_millis(50));
    }
}

/// Chương trình nghe ở hai cổng đó, chạy ở đích.
#[test]
#[ignore = "các test khác gọi nó từ bên trong mạng ảo"]
fn serve() {
    if std::env::var_os("LAB_SERVER").is_none() {
        return;
    }
    let [Port::Tcp(tcp), Port::Udp(udp)] = PORTS else { unreachable!() };
    // Trên Linux, địa chỉ này nhận cả IPv4 lẫn IPv6. Máy tắt IPv6 thì chỉ còn IPv4.
    let any: IpAddr = if UdpSocket::bind("[::]:0").is_ok() { Ipv6Addr::UNSPECIFIED.into() } else { Ipv4Addr::UNSPECIFIED.into() };
    let listener = TcpListener::bind((any, tcp)).unwrap();
    std::thread::spawn(move || listener.incoming().for_each(drop));
    let socket = UdpSocket::bind((any, udp)).unwrap();
    while let Ok((_, from)) = socket.recv_from(&mut [0; 64]) {
        let _ = socket.send_to(b"day", from);
    }
}

type Family = &'static str;
const V4: Family = "4";
const V6: Family = "6";

/// Địa chỉ trong mạng ảo, cùng cách đặt với `lab.sh`.
fn address(family: Family, net: u8, host: u8) -> String {
    if family == V6 {
        IpAddr::from([0xfd09, u16::from_str_radix(&net.to_string(), 16).unwrap(), 0, 0, 0, 0, 0, host.into()]).to_string()
    } else {
        format!("10.9.{net}.{host}")
    }
}

/// Bắt đầu đo sát lúc mạng đổi hơn chừng này ms thì không biết gói gặp mạng cũ hay mạng mới.
const EDGE: i64 = 50;

/// Những gì ghi lại được khi chạy một kịch bản.
struct Recording {
    text: String,
    stages: Vec<(i64, String)>,
    rounds: Vec<(i64, String)>,
    changes: Vec<(i64, String)>,
    ports: Vec<(i64, String)>,
}

impl Recording {
    /// `None` nếu máy này không dựng được mạng ảo.
    fn of(scenario: &str, family: Family) -> Option<Self> {
        let supported = Command::new("unshare")
            .args(["--user", "--map-root-user", "--net", "ip", "link", "add", "x0", "type", "veth", "peer", "name", "x1"])
            .output()
            .is_ok_and(|output| output.status.success());
        if !supported {
            eprintln!("BỎ QUA: máy này không cho dựng mạng ảo (cần unshare, ip và user namespace)");
            return None;
        }
        // Wine không có hàm gửi ping IPv6.
        if family == V6 && (std::env::var_os("LAB_WATCHER").is_some() || UdpSocket::bind("[::1]:0").is_err()) {
            eprintln!("BỎ QUA: ở đây không thử được IPv6");
            return None;
        }
        let output = Command::new("bash")
            .arg(concat!(env!("CARGO_MANIFEST_DIR"), "/tests/lab.sh"))
            .arg(std::env::var_os("LAB_WATCHER").map_or_else(|| std::env::current_exe().unwrap(), Into::into))
            .args([if scenario == "cong" { "watch_ports" } else { "watch" }, "--exact", "--ignored", "--nocapture"])
            .env("LAB_SCENARIO", scenario)
            .env("LAB_FAMILY", family)
            .env("LAB_SERVER", std::env::current_exe().unwrap())
            .output()
            .unwrap();
        let text = String::from_utf8_lossy(&output.stdout).replace('\r', "");
        println!("{text}{}", String::from_utf8_lossy(&output.stderr));
        assert!(output.status.success(), "lab.sh hỏng");
        let words = |prefix: &str| -> Vec<(i64, String)> {
            let line = |line: &str| line.strip_prefix(prefix)?.split_once(' ').map(|(at, rest)| (at.parse().unwrap(), rest.to_owned()));
            text.lines().filter_map(line).collect()
        };
        Some(Self { stages: words("STAGE "), rounds: words("ROUND "), changes: words("CHANGE "), ports: words("PORT "), text })
    }

    fn start(&self, stage: &str) -> i64 {
        self.stages.iter().find(|(_, name)| name == stage).expect(stage).0
    }

    /// Các hop và lý do không gửi được của từng vòng bắt đầu trong chặng này.
    fn during(&self, stage: &str) -> Vec<(&str, &str)> {
        self.pairs(&self.rounds, stage)
    }

    /// Kết quả mỗi lần thử một cổng trong chặng này, bỏ lần đầu vì mạng có thể đang đổi dở.
    fn outcomes(&self, port: Port, stage: &str) -> Vec<&str> {
        let code = port.code();
        self.pairs(&self.ports, stage).into_iter().filter(|(name, _)| *name == code).map(|(_, outcome)| outcome).skip(1).collect()
    }

    fn pairs<'a>(&self, lines: &'a [(i64, String)], stage: &str) -> Vec<(&'a str, &'a str)> {
        let start = self.start(stage);
        let end = self.stages.iter().map(|(at, _)| *at).find(|at| *at > start).unwrap_or(i64::MAX);
        let inside = lines.iter().filter(|(at, _)| (start..end - EDGE).contains(at));
        inside.map(|(_, line)| line.split_once(' ').unwrap()).collect()
    }
}

/// Gói rời máy 1 ms trước khi đường bị cắt thì vẫn gặp đường đã cắt, nên không chặng nào nhận vòng đó.
#[test]
fn a_round_on_the_edge_belongs_to_no_stage() {
    let lines = |lines: &[(i64, &str)]| lines.iter().map(|(at, text)| (*at, (*text).to_owned())).collect::<Vec<_>>();
    let seen = Recording {
        text: String::new(),
        stages: lines(&[(1000, "truoc"), (2000, "sau")]),
        rounds: lines(&[(1800, ".... -"), (1999, "..*! -"), (2000, "!*** -")]),
        changes: vec![],
        ports: vec![],
    };
    assert_eq!(seen.during("truoc"), [("....", "-")]);
    assert_eq!(seen.during("sau"), [("!***", "-")]);
}

/// r4 hay im lặng, vì nó giữ mức hạn chế trả lời mặc định của Linux.
fn is_healthy((hops, error): &(&str, &str)) -> bool {
    ["....", "..*."].contains(hops) && *error == "-"
}

#[test]
fn real_route_change_is_detected_once() {
    doi_duong(V4);
}

#[test]
fn real_route_change_is_detected_once_over_ipv6() {
    doi_duong(V6);
}

fn doi_duong(family: Family) {
    let Some(seen) = Recording::of("doi-duong", family) else { return };
    assert!(seen.text.contains("PENDING 5 5\n"), "lỗi ICMP cũ làm lệnh gửi sau không đi");
    let steady = [seen.during("binh-thuong"), seen.during("doi-duong")].concat();
    assert!(steady.len() >= 16, "chỉ có {} vòng", steady.len());
    assert!(steady.iter().all(is_healthy), "mất gói giả hoặc số ms vô lý: {steady:?}");
    assert!(steady.iter().filter(|(hops, _)| *hops == "..*.").count() >= 5, "r4 phải là hop hay im lặng");

    assert_eq!(seen.changes.len(), 1, "{:?}", seen.changes);
    let (at, routes) = &seen.changes[0];
    let lag = at - seen.start("doi-duong");
    assert!((0..=400).contains(&lag), "ghi sai lúc đổi đường, lệch {lag} ms");
    let (old, new) = routes.split_once(" > ").unwrap();
    let (first, goal) = (address(family, 0, 1), format!(" {}", address(family, 4, 2)));
    assert!(old.starts_with(&format!("{first} {} ", address(family, 1, 2))) && old.ends_with(&goal), "{old}");
    assert!(new.starts_with(&format!("{first} {} ", address(family, 11, 2))) && new.ends_with(&goal), "{new}");

    assert!(seen.during("khong-toi-duoc").iter().any(|(hops, _)| hops.contains('!')));
}

#[test]
fn trouble_near_home_is_not_blamed_on_the_route() {
    hong_gan_nha(V4);
}

#[test]
fn trouble_near_home_is_not_blamed_on_the_route_over_ipv6() {
    hong_gan_nha(V6);
}

fn hong_gan_nha(family: Family) {
    let Some(seen) = Recording::of("hong-gan-nha", family) else { return };
    let dead = seen.during("router-chet");
    let (last, earlier) = dead.split_last().unwrap();
    assert!(
        earlier.len() >= 4 && earlier[1..].iter().all(|(hops, _)| *hops == "****"),
        "router đầu tiên chết thì không hop nào trả lời: {dead:?}"
    );
    // Gói gửi ngay trước khi router sống lại thì nằm chờ trong máy, rồi được trả lời muộn. r4 có thể vẫn im lặng.
    assert!(["****", "cccc", "cc*c"].contains(&last.0), "{dead:?}");
    let unplugged = seen.during("rut-day");
    let reason = if family == V6 { "đường ra IPv6" } else { "dây mạng" };
    assert!(unplugged.iter().any(|(hops, error)| *hops == "****" && error.contains(reason)), "rút dây phải thấy lý do: {unplugged:?}");
    let recovered = seen.during("cam-day");
    assert!(recovered.iter().all(|(hops, _)| hops.len() == 4), "{recovered:?}");
    assert!(recovered.len() >= 5 && recovered[recovered.len() - 3..].iter().all(is_healthy), "{recovered:?}");
    assert!(seen.changes.is_empty(), "mất mạng không phải là đổi đường: {:?}", seen.changes);
}

#[test]
fn ports_tell_refusal_from_silence() {
    cong(V4);
}

#[test]
fn ports_tell_refusal_from_silence_over_ipv6() {
    cong(V6);
}

fn cong(family: Family) {
    let Some(seen) = Recording::of("cong", family) else { return };
    let [tcp, udp] = PORTS;
    let all = |port, stage: &str, expected: &str| {
        let outcomes = seen.outcomes(port, stage);
        assert!(!outcomes.is_empty() && outcomes.iter().all(|outcome| *outcome == expected), "{} lúc {stage}: {outcomes:?}", port.code());
    };
    for port in PORTS {
        all(port, "binh-thuong", "duoc");
        all(port, "bi-chan", "Silent");
        let way = if family == V6 { "IPv6" } else { "mạng" };
        all(port, "mat-mang", &format!("Failed(\"máy này không có đường ra {way}\")"));
        all(port, "thong-lai", "duoc");
    }
    all(tcp, "tat-may-chu", "Refused");
    // Wine đọc mất lời từ chối trước khi chương trình kịp đọc. Linux và Windows thật thì báo lại.
    let is_wine = std::env::var_os("LAB_WATCHER").is_some();
    all(udp, "tat-may-chu", if is_wine { "Silent" } else { "Refused" });
    if family == V6 {
        // Với TCP qua IPv6, Linux có nghe router báo không tới được, nhưng không cho chương trình biết.
        all(tcp, "khong-toi-duoc", "Silent");
    } else {
        // Router Linux báo "không tới được" 5 lần liền rồi chỉ mỗi giây một lần, nên có lần thử không nghe thấy gì.
        let unreachable = "Failed(\"không tới được máy đích\")";
        let outcomes = seen.outcomes(tcp, "khong-toi-duoc");
        assert!(
            outcomes.contains(&unreachable) && outcomes.iter().all(|outcome| [unreachable, "Silent"].contains(outcome)),
            "{outcomes:?}"
        );
    }
    // Router báo không tới được thì hệ điều hành không cho chương trình UDP biết.
    all(udp, "khong-toi-duoc", "Silent");
}
