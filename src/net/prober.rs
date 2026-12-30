//! Lịch gửi và nhận theo vòng. Không tự đọc đồng hồ và không đụng tới mạng, nên kiểm thử được bằng thời gian giả.

use crate::model::{HopResult, MAX_HOPS, Millis, ReplyKind, Round};
use crate::net::socket::{Arrival, Stamp, rtt_us};
use std::collections::{HashMap, VecDeque};
use std::time::{Duration, Instant};

#[cfg(test)]
mod tests;

/// Đích trông như ở xa hơn trong chừng này vòng liền thì mới tin là nó đã ở xa hơn.
const FARTHER_ROUNDS: u32 = 5;

#[derive(Clone, Copy, Debug)]
pub struct ProbeConfig {
    /// Khoảng cách giữa hai vòng.
    pub interval: Duration,
    /// Quá thời gian này mà chưa có trả lời thì tính là mất.
    pub timeout: Duration,
    /// Khoảng cách giữa hai gói trong một vòng.
    pub gap: Duration,
    pub max_hops: u8,
}

impl Default for ProbeConfig {
    fn default() -> Self {
        Self { interval: Duration::from_millis(2500), timeout: Duration::from_secs(2), gap: Duration::from_millis(4), max_hops: MAX_HOPS }
    }
}

#[derive(Clone, Debug)]
pub struct Report {
    pub round: Round,
    /// Lý do máy này không gửi được gói, ví dụ mất mạng.
    pub send_error: Option<String>,
}

#[derive(Debug)]
pub enum Action {
    Send { ttl: u8, seq: u16 },
    Wait(Instant),
    Finished(Report),
}

pub struct Prober {
    config: ProbeConfig,
    next_round: Instant,
    next_send: Instant,
    seq: u16,
    round_id: u64,
    /// Các vòng chưa chốt, cũ trước. Vòng cuối có thể vẫn đang gửi.
    open: VecDeque<OpenRound>,
    in_flight: HashMap<u16, Flight>,
    /// Vòng kế tiếp gửi tới hop này: đúng hop của đích nếu vừa thấy đích, nếu không thì dò hết.
    depth: u8,
    /// Lần gần nhất đích trả lời thì nó ở hop này.
    known_length: usize,
    /// Số vòng liền đích trông như ở xa hơn `known_length`.
    farther: u32,
}

struct Flight {
    round: u64,
    ttl: u8,
    sent: Option<Stamp>,
}

struct OpenRound {
    id: u64,
    at: Millis,
    next_ttl: u8,
    /// Phần tử 0 là hop 1; `None` là chưa có kết quả.
    results: Vec<Option<HopResult>>,
    /// Tính từ lúc gửi gói cuối cùng.
    deadline: Instant,
    /// Hop đầu tiên không gửi được và lý do.
    send_error: Option<(u8, String)>,
}

impl OpenRound {
    fn all_sent(&self) -> bool {
        usize::from(self.next_ttl) > self.results.len()
    }

    fn settled(&self, now: Instant) -> bool {
        // Hop nằm sau đích không có ý nghĩa, không cần đợi.
        let ends =
            |hop: &Option<HopResult>| matches!(hop, Some(HopResult::Reply { kind: ReplyKind::Destination | ReplyKind::Unreachable, .. }));
        let needed = self.results.iter().position(ends).unwrap_or(self.results.len() - 1);
        self.all_sent() && (now >= self.deadline || self.results[..=needed].iter().all(Option::is_some))
    }
}

impl Prober {
    pub fn new(config: ProbeConfig, start: Instant) -> Self {
        Self {
            config,
            next_round: start,
            next_send: start,
            seq: 0,
            round_id: 0,
            open: VecDeque::new(),
            in_flight: HashMap::new(),
            depth: config.max_hops,
            known_length: 0,
            farther: 0,
        }
    }

    /// Việc cần làm ngay lúc này. Gọi lặp lại cho tới khi nhận được `Wait`.
    pub fn next(&mut self, now: Instant, wall: Millis) -> Action {
        if let Some(round) = self.open.pop_front_if(|round| round.settled(now)) {
            return Action::Finished(self.close(round));
        }
        let sending = self.open.back().is_some_and(|round| !round.all_sent());
        if !sending && now >= self.next_round {
            self.start_round(now, wall);
        } else if !sending {
            let deadline = self.open.front().map(|round| round.deadline);
            return Action::Wait(deadline.map_or(self.next_round, |deadline| deadline.min(self.next_round)));
        }
        if now < self.next_send {
            return Action::Wait(self.next_send);
        }
        self.next_send = now + self.config.gap;
        self.seq = self.seq.wrapping_add(1);
        let round = self.open.back_mut().expect("đang có vòng gửi dở");
        let ttl = round.next_ttl;
        round.next_ttl += 1;
        round.deadline = now + self.config.timeout;
        self.in_flight.insert(self.seq, Flight { round: round.id, ttl, sent: None });
        Action::Send { ttl, seq: self.seq }
    }

    pub fn sent(&mut self, seq: u16, at: Stamp) {
        if let Some(flight) = self.in_flight.get_mut(&seq) {
            flight.sent = Some(at);
        }
    }

    pub fn send_failed(&mut self, seq: u16, error: String) {
        let Some(flight) = self.in_flight.remove(&seq) else { return };
        if let Some(round) = self.record(&flight, HopResult::Lost) {
            round.send_error.get_or_insert((flight.ttl, error));
        }
    }

    pub fn received(&mut self, arrival: &Arrival) {
        // Không còn trong danh sách nghĩa là về quá muộn hoặc bị lặp.
        let Some(flight) = self.in_flight.remove(&arrival.seq) else { return };
        let Some(sent) = flight.sent else { return };
        let rtt_us = rtt_us(sent, arrival);
        let result = if u128::from(rtt_us) > self.config.timeout.as_micros() {
            HopResult::Lost
        } else {
            HopResult::Reply { from: arrival.from, rtt_us, kind: arrival.kind }
        };
        self.record(&flight, result);
    }

    pub fn set_interval(&mut self, interval: Duration, now: Instant) {
        self.config.interval = interval;
        self.next_round = self.next_round.min(now + interval);
    }

    fn record(&mut self, flight: &Flight, result: HopResult) -> Option<&mut OpenRound> {
        let round = self.open.iter_mut().find(|round| round.id == flight.round)?;
        round.results[usize::from(flight.ttl) - 1] = Some(result);
        Some(round)
    }

    fn start_round(&mut self, now: Instant, wall: Millis) {
        self.round_id += 1;
        self.open.push_back(OpenRound {
            id: self.round_id,
            at: wall,
            next_ttl: 1,
            results: vec![None; self.depth.into()],
            deadline: now + self.config.timeout,
            send_error: None,
        });
        self.next_send = now;
        self.next_round += self.config.interval;
        if self.next_round <= now {
            // Vừa bị gián đoạn lâu, ví dụ máy ngủ: tính nhịp lại từ đầu thay vì gửi bù.
            self.next_round = now + self.config.interval;
        }
    }

    fn close(&mut self, round: OpenRound) -> Report {
        self.in_flight.retain(|_, flight| flight.round != round.id);
        let mut hops: Vec<_> = round.results.into_iter().map(|hop| hop.unwrap_or(HopResult::Lost)).collect();
        let apparent = length_to(ReplyKind::Destination, &hops);
        let destination = apparent.filter(|length| self.is_plausible(*length, &hops));
        if let Some(length) = destination {
            hops.truncate(length);
            self.known_length = length;
        } else {
            if apparent.is_some() {
                hops.truncate(self.known_length);
            }
            let last_answer = hops.iter().rposition(|hop| *hop != HopResult::Lost).map(|hop| hop + 1);
            // Router báo không tới được cho mọi gói đi xa hơn nó; chỉ giữ lời báo đầu tiên.
            let answered = length_to(ReplyKind::Unreachable, &hops).or(last_answer).unwrap_or(0);
            hops.truncate(answered);
            // Đích không trả lời thì các hop đã biết vẫn phải được ghi là mất gói.
            hops.resize(answered.max(self.known_length), HopResult::Lost);
        }
        self.depth = destination.map_or(self.config.max_hops, |length| length as u8);
        // Tới được đích rồi thì không gửi được gói đi xa hơn cũng không sao.
        let matters = |(ttl, _): &(u8, String)| destination.is_none_or(|length| usize::from(*ttl) <= length);
        let send_error = round.send_error.filter(matters).map(|(_, error)| error);
        Report { round: Round { at: round.at, hops }, send_error }
    }

    /// Đích trả lời cả những gói có TTL dư, nên khi gói dừng đúng ở nó bị mất thì nó trông như ở xa hơn.
    /// Tin ngay thì vừa sai đường đi, vừa giấu mất lần mất gói đó.
    fn is_plausible(&mut self, length: usize, hops: &[HopResult]) -> bool {
        let is_router = |hop: &HopResult| matches!(hop, HopResult::Reply { kind: ReplyKind::Transit, .. });
        let known = self.known_length;
        if known == 0 || length <= known || hops[known - 1..length].iter().any(is_router) {
            self.farther = 0;
            return true;
        }
        self.farther += 1;
        self.farther >= FARTHER_ROUNDS
    }
}

/// Số hop tới trả lời đầu tiên thuộc loại này.
fn length_to(wanted: ReplyKind, hops: &[HopResult]) -> Option<usize> {
    let found = |hop: &HopResult| matches!(hop, HopResult::Reply { kind, .. } if *kind == wanted);
    hops.iter().position(found).map(|hop| hop + 1)
}
