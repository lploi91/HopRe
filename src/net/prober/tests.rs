use super::*;
use crate::model::{HopResult, ReplyKind};
use std::net::{IpAddr, Ipv4Addr};

const DEST: IpAddr = IpAddr::V4(Ipv4Addr::new(9, 9, 9, 9));

fn router(n: u8) -> IpAddr {
    IpAddr::V4(Ipv4Addr::new(10, 0, 0, n))
}

type Answer = Option<(IpAddr, ReplyKind, u64)>;

fn transit(n: u8, ms: u64) -> Answer {
    Some((router(n), ReplyKind::Transit, ms))
}

fn dest(ms: u64) -> Answer {
    Some((DEST, ReplyKind::Destination, ms))
}

/// Ba router rồi tới đích ở hop 4.
fn healthy(ttl: u8) -> Answer {
    match ttl {
        1 => transit(1, 1),
        2 => transit(2, 5),
        3 => transit(3, 9),
        _ => dest(12),
    }
}

fn hop(answer: Answer) -> HopResult {
    answer.map_or(HopResult::Lost, |(from, kind, ms)| HopResult::Reply { from, kind, rtt_us: ms as u32 * 1000 })
}

/// Chạy `Prober` với đồng hồ và mạng giả lập.
struct Sim {
    prober: Prober,
    start: Instant,
    now: Instant,
    round: usize,
    sends: Vec<(usize, u8)>,
    on_the_way: Vec<Arrival>,
    finished: Vec<(Duration, Report)>,
}

impl Sim {
    fn new(config: ProbeConfig) -> Self {
        let start = Instant::now();
        Self {
            prober: Prober::new(config, start),
            start,
            now: start,
            round: 0,
            sends: Vec::new(),
            on_the_way: Vec::new(),
            finished: Vec::new(),
        }
    }

    /// `network(vòng, ttl)` cho biết ai trả lời và sau bao nhiêu ms.
    fn run_for(&mut self, time: Duration, network: impl Fn(usize, u8) -> Answer) {
        let end = self.now + time;
        while self.now < end {
            let elapsed = self.now - self.start;
            match self.prober.next(self.now, elapsed.as_millis() as Millis) {
                Action::Send { ttl, seq } => {
                    self.round += usize::from(ttl == 1);
                    self.sends.push((self.round, ttl));
                    self.prober.sent(seq, Stamp { wall_ns: 0, mono: self.now });
                    if let Some((from, kind, ms)) = network(self.round, ttl) {
                        let mono = self.now + Duration::from_millis(ms);
                        self.on_the_way.push(Arrival { seq, from, kind, wall_ns: None, mono });
                    }
                }
                Action::Finished(report) => self.finished.push((elapsed, report)),
                Action::Wait(until) => {
                    assert!(until > self.now, "chờ tới một thời điểm đã qua");
                    let until = until.min(end);
                    let first = (0..self.on_the_way.len()).min_by_key(|&i| self.on_the_way[i].mono);
                    match first {
                        Some(i) if self.on_the_way[i].mono <= until => {
                            let arrival = self.on_the_way.remove(i);
                            self.now = self.now.max(arrival.mono);
                            self.prober.received(&arrival);
                        }
                        _ => self.now = until,
                    }
                }
            }
        }
    }

    fn sent_in(&self, round: usize) -> usize {
        self.sends.iter().filter(|(r, _)| *r == round).count()
    }

    fn hops(&self, index: usize) -> &[HopResult] {
        &self.finished[index].1.round.hops
    }
}

fn secs(s: f64) -> Duration {
    Duration::from_secs_f64(s)
}

#[test]
fn sweeps_thirty_hops_then_only_up_to_destination() {
    let mut sim = Sim::new(ProbeConfig::default());
    sim.run_for(secs(4.0), |_, ttl| healthy(ttl));
    assert_eq!((sim.sent_in(1), sim.sent_in(2)), (30, 4));
    assert_eq!(sim.finished.len(), 2);
    let expected: Vec<_> = (1..=4).map(|ttl| hop(healthy(ttl))).collect();
    assert_eq!(sim.hops(0), expected);
    assert_eq!(sim.hops(1), expected);
    assert_eq!(sim.finished[1].1.round.at, 2500);
}

#[test]
fn finishes_as_soon_as_everyone_answered() {
    let mut sim = Sim::new(ProbeConfig::default());
    sim.run_for(secs(1.0), |_, ttl| healthy(ttl));
    assert!(sim.finished[0].0 < Duration::from_millis(200), "chốt lúc {:?}", sim.finished[0].0);
}

#[test]
fn lost_destination_is_recorded_then_swept_again() {
    let mut sim = Sim::new(ProbeConfig::default());
    sim.run_for(secs(9.0), |round, ttl| if round == 2 && ttl == 4 { None } else { healthy(ttl) });
    assert_eq!(sim.hops(1), [hop(healthy(1)), hop(healthy(2)), hop(healthy(3)), HopResult::Lost]);
    assert_eq!((sim.sent_in(2), sim.sent_in(3), sim.sent_in(4)), (4, 30, 4));
}

#[test]
fn late_reply_counts_as_lost() {
    let mut sim = Sim::new(ProbeConfig::default());
    sim.run_for(secs(9.0), |round, ttl| match (round, ttl) {
        (2, 4) => dest(2001),
        // Vòng dò gửi 30 gói mất 116 ms, nên trả lời này về trước hạn của vòng nhưng quá hạn của chính nó.
        (3, 1) => transit(1, 2050),
        _ => healthy(ttl),
    });
    assert_eq!(sim.hops(1)[3], HopResult::Lost);
    assert_eq!(sim.hops(2)[0], HopResult::Lost);
    assert_eq!(sim.hops(2)[3], hop(healthy(4)));
}

#[test]
fn rounds_may_overlap() {
    let config = ProbeConfig { interval: secs(1.0), ..ProbeConfig::default() };
    let mut sim = Sim::new(config);
    sim.run_for(secs(6.0), |_, ttl| if ttl == 1 { transit(1, 1500) } else { dest(1500) });
    assert!(sim.finished.len() >= 4, "chỉ có {} vòng", sim.finished.len());
    for (_, report) in &sim.finished {
        assert_eq!(report.round.hops, [hop(transit(1, 1500)), hop(dest(1500))]);
    }
}

#[test]
fn no_catch_up_burst_after_suspend() {
    let mut sim = Sim::new(ProbeConfig::default());
    sim.run_for(secs(3.0), |_, ttl| healthy(ttl));
    let before = sim.round;
    sim.now += Duration::from_secs(3600);
    sim.run_for(secs(1.0), |_, ttl| healthy(ttl));
    assert_eq!(sim.round - before, 1);
}

#[test]
fn send_failure_is_loss_with_reason() {
    let mut sim = Sim::new(ProbeConfig::default());
    sim.run_for(secs(2.0), |_, ttl| healthy(ttl));
    let mut now = sim.start + secs(2.5);
    loop {
        match sim.prober.next(now, 2500) {
            Action::Send { seq, .. } => sim.prober.send_failed(seq, "mạng ngắt".into()),
            Action::Wait(until) => now = until,
            Action::Finished(report) => {
                assert_eq!(report.round.hops, [HopResult::Lost; 4]);
                assert_eq!(report.send_error.as_deref(), Some("mạng ngắt"));
                assert!(now < sim.start + secs(3.0), "không cần đợi hết giờ khi biết chắc gói chưa đi");
                break;
            }
        }
    }
}

#[test]
fn silent_destination_keeps_known_hops() {
    let mut sim = Sim::new(ProbeConfig::default());
    sim.run_for(secs(5.0), |_, ttl| if ttl <= 3 { healthy(ttl) } else { None });
    assert_eq!(sim.hops(0), [hop(healthy(1)), hop(healthy(2)), hop(healthy(3))]);
    assert_eq!(sim.sent_in(2), 30);
}

#[test]
fn unreachable_ends_the_round() {
    let refuse = Some((router(2), ReplyKind::Unreachable, 7));
    let mut sim = Sim::new(ProbeConfig::default());
    sim.run_for(secs(2.4), |_, ttl| if ttl <= 2 { healthy(ttl) } else { refuse });
    assert_eq!(sim.hops(0), [hop(healthy(1)), hop(healthy(2)), hop(refuse)]);
}

#[test]
fn unreachable_midway_still_counts_the_hops_behind_it_as_lost() {
    let refuse = Some((router(1), ReplyKind::Unreachable, 7));
    let mut sim = Sim::new(ProbeConfig::default());
    sim.run_for(secs(4.9), |round, ttl| if round == 1 || ttl == 1 { healthy(ttl) } else { refuse });
    assert_eq!(sim.hops(1), [hop(healthy(1)), hop(refuse), HopResult::Lost, HopResult::Lost]);
}

#[test]
fn sequence_wraps_around() {
    let mut sim = Sim::new(ProbeConfig::default());
    sim.prober.seq = u16::MAX - 10;
    sim.run_for(secs(4.0), |_, ttl| healthy(ttl));
    assert_eq!(sim.finished.len(), 2);
    assert!(sim.finished.iter().all(|(_, r)| r.round.destination_rtt() == Some(12_000)));
}

#[test]
fn shorter_interval_applies_at_once() {
    let mut sim = Sim::new(ProbeConfig { interval: secs(60.0), ..ProbeConfig::default() });
    sim.run_for(secs(1.0), |_, ttl| healthy(ttl));
    sim.prober.set_interval(secs(1.0), sim.now);
    sim.run_for(secs(1.5), |_, ttl| healthy(ttl));
    assert_eq!(sim.round, 2);
}

#[test]
fn failure_to_probe_past_the_destination_is_not_a_problem() {
    let mut sim = Sim::new(ProbeConfig::default());
    let now = sim.now;
    let mut clock = now;
    let report = loop {
        match sim.prober.next(clock, 0) {
            Action::Send { ttl, seq } if ttl <= 4 => {
                sim.prober.sent(seq, Stamp { wall_ns: 0, mono: clock });
                let (from, kind, _) = healthy(ttl).unwrap();
                sim.prober.received(&Arrival { seq, from, kind, wall_ns: None, mono: clock });
            }
            Action::Send { seq, .. } => sim.prober.send_failed(seq, "mạng ngắt".into()),
            Action::Wait(until) => clock = until,
            Action::Finished(report) => break report,
        }
    };
    assert_eq!(report.round.hops.len(), 4);
    assert_eq!(report.send_error, None);
}

/// Đích trả lời cả gói có TTL lớn hơn, nên một gói mất ở đúng hop của nó làm nó trông như ở xa hơn.
#[test]
fn lost_probe_at_the_destination_does_not_push_it_away() {
    let mut sim = Sim::new(ProbeConfig::default());
    sim.run_for(secs(9.9), |round, ttl| if round > 1 && ttl == 4 { None } else { healthy(ttl) });
    assert_eq!(sim.sent_in(3), 30);
    for index in 1..3 {
        assert_eq!(sim.hops(index), [hop(healthy(1)), hop(healthy(2)), hop(healthy(3)), HopResult::Lost], "vòng {}", index + 1);
    }
}

#[test]
fn network_returning_mid_sweep_does_not_push_the_destination_away() {
    let mut sim = Sim::new(ProbeConfig::default());
    sim.run_for(secs(7.4), |round, ttl| match round {
        1 => healthy(ttl),
        2 => None,
        _ => healthy(ttl).filter(|_| ttl > 21),
    });
    assert_eq!(sim.hops(2), [HopResult::Lost; 4]);
}

#[test]
fn longer_path_is_accepted_at_once_when_a_router_took_the_old_place() {
    let mut sim = Sim::new(ProbeConfig::default());
    sim.run_for(secs(7.4), |round, ttl| match (round, ttl) {
        (1, _) | (_, 1..=3) => healthy(ttl),
        (_, 4) => transit(4, 11),
        _ => dest(12),
    });
    assert_eq!((sim.hops(2).len(), sim.hops(2)[3]), (5, hop(transit(4, 11))));
}

#[test]
fn longer_path_through_a_silent_hop_is_accepted_after_a_while() {
    let mut sim = Sim::new(ProbeConfig::default());
    sim.run_for(secs(30.0), |round, ttl| if round > 1 && ttl == 4 { None } else { healthy(ttl) });
    let lengths: Vec<_> = (0..10).map(|i| sim.hops(i).len()).collect();
    assert_eq!(lengths, [4, 4, 4, 4, 4, 4, 5, 5, 5, 5]);
}

/// Mỗi gói mất độc lập với xác suất 40%. Vòng dò lại không được làm đẹp con số.
#[test]
fn heavy_loss_is_measured_without_bias() {
    let mut sim = Sim::new(ProbeConfig::default());
    let seed = std::cell::Cell::new(5_u64);
    sim.run_for(Duration::from_secs(2500 * 4), |_, ttl| {
        seed.set(seed.get().wrapping_mul(6364136223846793005).wrapping_add(1442695040888963407));
        healthy(ttl).filter(|_| (seed.get() >> 33) % 100 >= 40)
    });
    let rounds = sim.finished.len();
    let lost = sim.finished.iter().filter(|(_, r)| r.round.destination_rtt().is_none()).count();
    let percent = lost as f64 * 100.0 / rounds as f64;
    assert!((37.0..43.0).contains(&percent), "đo được {percent:.1}% trên {rounds} vòng");
}
