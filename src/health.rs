//! Các đích, các cổng và các nơi nhận tin đang ra sao, nói bằng lời.

use crate::format;
use crate::model::{HopResult, Millis, Port};
use crate::monitor::{Delivery, Outlet, PortState, Target};
use crate::net::port::{Outcome, translated};
use crate::send::{Channel, Service};
use crate::{tr, trf};

/// Tình trạng xét trên chừng này vòng gần nhất.
const LATEST: usize = 20;
/// Đích im lặng chừng này vòng liền thì coi là mất kết nối.
const DOWN_ROUNDS: usize = 3;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Health<'a> {
    Paused,
    /// Máy này không gửi được gói, kèm lý do.
    Stuck(&'a str),
    Starting,
    Good,
    /// Mất `lost` trong `sent` gói gần nhất.
    Lossy {
        lost: usize,
        sent: usize,
    },
    /// Đích vốn có trả lời nhưng nay im hẳn. `since` là vòng đầu tiên bị mất, nếu còn trong bộ nhớ.
    Down {
        since: Option<Millis>,
    },
    /// Đích không trả lời ping dù các router trên đường vẫn trả lời.
    Mute,
}

pub fn health(target: &Target, now: Millis) -> Health<'_> {
    if target.row.paused {
        return Health::Paused;
    }
    if let Some(reason) = &target.problem {
        return Health::Stuck(reason);
    }
    let oldest = now - Millis::from(target.row.interval_ms) * (LATEST as Millis + 5);
    let latest = || target.recent.iter().rev().take(LATEST).take_while(|round| round.at > oldest);
    let sent = latest().count();
    let lost = latest().filter(|round| round.destination_rtt().is_none()).count();
    if sent == 0 {
        return Health::Starting;
    }
    if lost == 0 {
        return Health::Good;
    }
    let answered_before = target.routes.last().is_some_and(|row| row.route.reached);
    if !answered_before && latest().any(|round| round.hops.iter().any(|hop| *hop != HopResult::Lost)) {
        return Health::Mute;
    }
    if latest().take_while(|round| round.destination_rtt().is_none()).count() < DOWN_ROUNDS {
        return if answered_before { Health::Lossy { lost, sent } } else { Health::Starting };
    }
    let last_answer = target.recent.iter().rposition(|round| round.destination_rtt().is_some());
    Health::Down { since: last_answer.and_then(|index| target.recent.get(index + 1)).map(|round| round.at) }
}

/// Tình trạng của đích tính cả các cổng đang canh, kèm lời.
pub fn standing(target: &Target, now: Millis) -> (Health<'_>, String) {
    let health = health(target, now);
    let is_certain = matches!(health, Health::Paused | Health::Stuck(_) | Health::Down { .. });
    if let Some(broken) = target.ports.iter().find(|known| known.is_down).filter(|_| !is_certain) {
        return (Health::Down { since: None }, format!("{} {}", broken.port, port_words(broken)));
    }
    // Nhiều máy chủ chặn ping, khi đó cổng mới là thứ cho biết nó còn sống.
    let is_open = |known: &&PortState| port_health(known) == Health::Good;
    if let Some(open) = target.ports.iter().find(is_open).filter(|_| health == Health::Mute) {
        return (Health::Good, trf!("Chặn ping, {} vẫn tốt", "Ping blocked, {} still fine", open.port));
    }
    let text = health.text(now);
    (health, text)
}

/// Một cổng thì vẽ cùng những hình như của đích.
pub fn port_health(known: &PortState) -> Health<'static> {
    match &known.latest {
        _ if known.is_down => Health::Down { since: None },
        Some((_, Outcome::Open { .. })) => Health::Good,
        Some(_) if !is_unclear(known) => Health::Lossy { lost: 1, sent: 1 },
        _ => Health::Starting,
    }
}

/// Cổng UDP im lặng mà chưa trả lời lần nào thì không biết là hỏng hay vốn như thế.
fn is_unclear(known: &PortState) -> bool {
    matches!((known.port, &known.latest), (Port::Udp(_), Some((_, Outcome::Silent | Outcome::Failed(_))))) && !known.answers
}

/// Lần thử gần nhất của một cổng ra sao, viết sau tên cổng.
pub fn port_words(known: &PortState) -> String {
    match (&known.latest, known.port) {
        (None, _) => tr!("chưa thử", "not checked yet").into(),
        (Some((_, Outcome::Open { rtt_us })), Port::Tcp(_)) => trf!("nối được sau {} ms", "connected in {} ms", format::ms(*rtt_us)),
        (Some((_, Outcome::Open { rtt_us })), Port::Udp(_)) => trf!("trả lời sau {} ms", "answered in {} ms", format::ms(*rtt_us)),
        _ if is_unclear(known) => tr!("im lặng, không rõ có chạy không", "silent, may or may not be running").into(),
        (Some((_, outcome)), _) => translated(&outcome.fault()),
    }
}

impl Health<'_> {
    pub fn text(&self, now: Millis) -> String {
        match self {
            Health::Paused => tr!("Đang tạm dừng", "Paused").into(),
            Health::Stuck(reason) => (*reason).to_owned(),
            Health::Starting => tr!("Đang đo vòng đầu tiên", "First round in progress").into(),
            Health::Good => tr!("Ổn định", "Stable").into(),
            Health::Lossy { lost, sent } => trf!("Mất {lost}/{sent} gói gần nhất", "Lost {lost} of last {sent}"),
            Health::Down { since: Some(since) } => trf!("Mất kết nối {} nay", "Down for {}", format::duration(now - since)),
            Health::Down { since: None } => tr!("Mất kết nối", "Down").into(),
            Health::Mute => tr!("Không trả lời ping", "No ping reply").into(),
        }
    }
}

/// Tên bot như người dùng thấy ở dịch vụ đó.
pub fn handle(service: Service, bot: &str) -> String {
    match service {
        Service::Zalo => bot.to_owned(),
        Service::Telegram => format!("@{bot}"),
    }
}

/// Nơi nhận này đang thế nào, và đó có phải là trục trặc không.
pub fn outlet_standing(channel: Channel, outlet: &Outlet, now: Millis) -> (bool, String) {
    let Outlet { is_on, link, waiting, latest } = outlet;
    let whom = match (channel, link) {
        (Channel::Bot(service), Some(link)) => trf!("Gửi cho {} qua {}", "Sends to {} via {}", link.name, handle(service, &link.bot)),
        (Channel::Bot(_), None) => return (false, tr!("Chưa nối", "Not connected").into()),
        (Channel::Desktop, _) => tr!("Hiện ở góc màn hình", "Shown in the corner of the screen").into(),
    };
    match latest {
        Some(Delivery::Trying) => (false, tr!("Đang gửi thử…", "Sending a test…").into()),
        Some(Delivery::Failed { reason, is_final }) => {
            let rest = match (waiting, is_final) {
                (0, _) => String::new(),
                (_, false) => trf!(" {waiting} việc đang đợi, sẽ tự gửi lại.", " {waiting} waiting, will retry automatically."),
                (_, true) => trf!(" {waiting} việc đang đợi.", " {waiting} waiting."),
            };
            (true, trf!("Chưa gửi được: {reason}.{rest}", "Not sent: {reason}.{rest}"))
        }
        _ if !is_on => (false, trf!("{whom}, đang tắt", "{whom}, turned off")),
        Some(Delivery::Arrived(at)) => (false, trf!("{whom}, tin gần nhất lúc {}", "{whom}, last message {}", format::moment(*at, now))),
        None => (false, whom),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::monitor::Link;
    use crate::route::testing::{DEST, round, route};
    use crate::store::{RouteRow, TargetRow};
    use std::sync::Arc;

    const NOW: Millis = 1_000_000_000;

    /// Các vòng cách nhau 2,5 giây, vòng cuối cách `NOW` 1 giây.
    fn target(path: &str, rounds: &[&str]) -> Target {
        let row = TargetRow { id: 1, host: "a".into(), addr: DEST, interval_ms: 2500, paused: false };
        let start = NOW - 1000 - 2500 * (rounds.len() as Millis - 1);
        let recent = rounds.iter().enumerate().map(|(i, text)| Arc::new(round(start + i as Millis * 2500, text))).collect();
        let routes = vec![RouteRow { id: 1, first: start, last: NOW, baseline: true, route: route(path) }];
        Target { row, recent, routes, rules: Default::default(), ports: Vec::new(), problem: None }
    }

    #[test]
    fn steady_target_is_good() {
        assert_eq!(health(&target("1 D", &["1 D"; 5]), NOW), Health::Good);
        assert_eq!(health(&target("1 * D", &["1 * D"; 5]), NOW), Health::Good, "hop giữa im lặng không sao");
    }

    #[test]
    fn recent_loss_is_counted() {
        let mut rounds = vec!["1 D"; 40];
        (rounds[5], rounds[30], rounds[35]) = ("1 *", "1 *", "1 *");
        assert_eq!(health(&target("1 D", &rounds), NOW), Health::Lossy { lost: 2, sent: 20 }, "chỉ xét 20 vòng cuối");
    }

    #[test]
    fn silence_after_answers_is_down() {
        let two = [&["1 D"; 5][..], &["1 *"; 2]].concat();
        assert_eq!(health(&target("1 D", &two), NOW), Health::Lossy { lost: 2, sent: 7 });
        let three = [&["1 D"; 5][..], &["1 *"; 3]].concat();
        assert_eq!(health(&target("1 D", &three), NOW), Health::Down { since: Some(NOW - 1000 - 2 * 2500) });
        assert_eq!(health(&target("1 D", &["* *"; 30]), NOW), Health::Down { since: None });
    }

    #[test]
    fn target_that_never_answers_is_mute() {
        assert_eq!(health(&target("1 2", &["1 2"; 30]), NOW), Health::Mute);
    }

    #[test]
    fn old_rounds_say_nothing_about_now() {
        let old = target("1 D", &["1 D"; 5]);
        assert_eq!(health(&old, NOW + 10 * 60_000), Health::Starting);
        assert_eq!(health(&target("", &[]), NOW), Health::Starting);
    }

    fn port(port: Port, latest: Option<Outcome>, is_down: bool, answers: bool) -> PortState {
        PortState { port, latest: latest.map(|outcome| (NOW, outcome)), is_down, answers }
    }

    #[test]
    fn broken_port_is_the_news_of_a_good_target() {
        let mut target = target("1 D", &["1 D"; 5]);
        target.ports = vec![port(Port::Tcp(80), Some(Outcome::Open { rtt_us: 900 }), false, true)];
        assert_eq!(standing(&target, NOW), (Health::Good, "Ổn định".into()));
        target.ports.push(port(Port::Tcp(443), Some(Outcome::Refused), true, false));
        assert_eq!(standing(&target, NOW), (Health::Down { since: None }, "TCP 443 bị từ chối".into()));
        target.row.paused = true;
        assert_eq!(standing(&target, NOW).0, Health::Paused);
    }

    #[test]
    fn open_port_speaks_for_a_target_that_blocks_ping() {
        let mut target = target("1 2", &["1 2"; 30]);
        target.ports = vec![port(Port::Udp(53), Some(Outcome::Silent), false, false)];
        assert_eq!(standing(&target, NOW).0, Health::Mute);
        target.ports.push(port(Port::Tcp(443), Some(Outcome::Open { rtt_us: 900 }), false, true));
        assert_eq!(standing(&target, NOW), (Health::Good, "Chặn ping, TCP 443 vẫn tốt".into()));
    }

    #[test]
    fn ports_are_described() {
        let (tcp, udp, open) = (Port::Tcp(443), Port::Udp(53), Some(Outcome::Open { rtt_us: 12_300 }));
        let told = |port: PortState| (port_words(&port), port_health(&port));
        let unclear = ("im lặng, không rõ có chạy không".to_owned(), Health::Starting);
        assert_eq!(told(port(tcp, None, false, false)), ("chưa thử".into(), Health::Starting));
        assert_eq!(told(port(tcp, Some(Outcome::Refused), true, false)), ("bị từ chối".into(), Health::Down { since: None }));
        assert_eq!(told(port(tcp, open.clone(), false, true)), ("nối được sau 12,3 ms".into(), Health::Good));
        assert_eq!(told(port(udp, open, false, true)), ("trả lời sau 12,3 ms".into(), Health::Good));
        assert_eq!(told(port(udp, Some(Outcome::Silent), false, false)), unclear);
        assert_eq!(told(port(udp, Some(Outcome::Failed("x".into())), false, false)), unclear);
        assert_eq!(told(port(udp, Some(Outcome::Silent), true, true)), ("không trả lời".into(), Health::Down { since: None }));
        assert_eq!(told(port(tcp, Some(Outcome::Silent), false, false)).1, Health::Lossy { lost: 1, sent: 1 }, "mới hỏng một lần");
    }

    #[test]
    fn paused_and_stuck_come_first() {
        let mut target = target("1 D", &["* *"; 5]);
        target.problem = Some("mất mạng".into());
        assert_eq!(health(&target, NOW), Health::Stuck("mất mạng"));
        target.row.paused = true;
        assert_eq!(health(&target, NOW), Health::Paused);
    }

    #[test]
    fn outlets_are_described() {
        let told = |channel, is_on, waiting, latest| {
            let link = (channel != Channel::Desktop).then(|| Link { bot: "baomang_bot".into(), name: "Lan Trần".into() });
            outlet_standing(channel, &Outlet { is_on, link, waiting, latest }, 0)
        };
        let telegram = Channel::Bot(Service::Telegram);
        assert_eq!(told(Channel::Desktop, true, 0, None), (false, "Hiện ở góc màn hình".into()));
        assert_eq!(told(telegram, true, 0, None), (false, "Gửi cho Lan Trần qua @baomang_bot".into()));
        assert_eq!(told(telegram, false, 0, None), (false, "Gửi cho Lan Trần qua @baomang_bot, đang tắt".into()));
        let arrived = told(Channel::Bot(Service::Zalo), true, 0, Some(Delivery::Arrived(0))).1;
        assert_eq!(arrived, format!("Gửi cho Lan Trần qua baomang_bot, tin gần nhất lúc {}", format::moment(0, 0)));
        let failed = |is_final| Some(Delivery::Failed { reason: "không có mạng".into(), is_final });
        assert_eq!(told(telegram, true, 3, failed(false)), (true, "Chưa gửi được: không có mạng. 3 việc đang đợi, sẽ tự gửi lại.".into()));
        assert_eq!(told(telegram, true, 3, failed(true)), (true, "Chưa gửi được: không có mạng. 3 việc đang đợi.".into()));
        assert_eq!(told(telegram, true, 0, failed(true)), (true, "Chưa gửi được: không có mạng.".into()));
        assert_eq!(told(telegram, true, 0, Some(Delivery::Trying)), (false, "Đang gửi thử…".into()));
        assert_eq!(outlet_standing(telegram, &Outlet::default(), 0), (false, "Chưa nối".into()));
    }
}
