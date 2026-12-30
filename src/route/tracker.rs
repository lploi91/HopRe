//! Phát hiện đổi đường.
//!
//! Ba loại bằng chứng được xử lý khác nhau:
//! - Hop im lặng: không nói lên điều gì.
//! - Địa chỉ lạ ở một hop đã biết: đủ [`CONFIRM_ROUNDS`] vòng liên tiếp thì là đổi đường. Nếu địa chỉ
//!   quen quay lại trước đó thì địa chỉ lạ trở thành *địa chỉ phụ* của hop, do chia tải. Hop chưa ổn định
//!   đủ lâu thì chưa biết có chia tải hay không, nên địa chỉ lạ phải giữ chỗ tới [`STEADY_ROUNDS`] vòng.
//! - Địa chỉ phụ, hoặc đích trông như ở xa hơn chỉ vì hop cũ của nó im lặng: phải chiếm hẳn hop
//!   trong [`TAKEOVER_ROUNDS`] vòng, vì vài vòng liên tiếp có thể chỉ là trùng hợp.

use super::{Route, RouteHop};
use crate::model::{HopResult, Millis, ReplyKind, Round};
use std::net::IpAddr;

#[cfg(test)]
mod tests;

/// Số vòng liên tiếp phải thấy đường mới thì mới báo.
pub const CONFIRM_ROUNDS: u32 = 3;
/// Hop trả lời bằng đúng một địa chỉ trong chừng này vòng thì mới tin là nó không chia tải.
pub const STEADY_ROUNDS: u32 = 10;
/// Địa chỉ đã biết là do chia tải phải chiếm hẳn hop trong chừng này vòng mới bị coi là đổi đường.
pub const TAKEOVER_ROUNDS: u32 = 30;
/// Địa chỉ phụ không thấy lại sau chừng này vòng thì quên đi.
pub const FORGET_ROUNDS: u64 = 200;
/// Thấy đích ở cuối đường trong chừng này vòng thì coi như đã biết chắc độ dài của đường.
const SETTLED_ROUNDS: u32 = 5;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Observed {
    Steady,
    /// Vẫn đường cũ, chỉ biết thêm chi tiết.
    Refined,
    /// Đã sang đường khác; `at` là vòng đầu tiên thấy đường mới.
    Changed {
        at: Millis,
    },
}

pub struct Tracker {
    target: IpAddr,
    round: u64,
    route: Option<Route>,
    /// Số vòng đã thấy đích ở đúng cuối đường hiện tại.
    end_rounds: u32,
    /// Số vòng mỗi hop của đường hiện tại đã trả lời bằng địa chỉ chính.
    steady: Vec<u32>,
    rivals: Vec<Rival>,
    strangers: Vec<Stranger>,
    candidate: Option<Candidate>,
}

/// Địa chỉ phụ đã biết của một hop.
struct Rival {
    hop: usize,
    addr: IpAddr,
    last_seen: u64,
    /// Số vòng liên tiếp hop này chỉ trả lời bằng địa chỉ này.
    streak: u32,
    streak_since: Millis,
}

/// Địa chỉ lạ, chưa rõ là đổi đường hay chia tải.
struct Stranger {
    hop: usize,
    addr: IpAddr,
    last_seen: u64,
}

struct Candidate {
    since: Millis,
    rounds: u32,
    /// Có hop vốn ổn định cũng đổi địa chỉ, nên không thể là chia tải.
    certain: bool,
    seen: Seen,
}

/// Những gì một hay nhiều vòng đo cho thấy. Không có hop im lặng ở cuối.
struct Seen {
    hops: Vec<Option<IpAddr>>,
    reached: bool,
}

impl Seen {
    fn new(round: &Round, target: IpAddr) -> Self {
        let mut seen = Self { hops: Vec::with_capacity(round.hops.len()), reached: false };
        for hop in &round.hops {
            seen.hops.push(match hop {
                HopResult::Reply { from, kind: ReplyKind::Transit, .. } => Some(*from),
                HopResult::Reply { kind: ReplyKind::Destination, .. } => Some(target),
                // "Không tới được" là tình trạng của đích, không cho biết router nào ở hop này.
                HopResult::Reply { kind: ReplyKind::Unreachable, .. } | HopResult::Lost => None,
            });
            if matches!(hop, HopResult::Reply { kind: ReplyKind::Destination, .. }) {
                seen.reached = true;
                break;
            }
        }
        seen.trim();
        seen
    }

    fn trim(&mut self) {
        while self.hops.last() == Some(&None) {
            self.hops.pop();
        }
    }

    fn at(&self, hop: usize) -> Option<IpAddr> {
        self.hops.get(hop).copied().flatten()
    }

    /// `groups` là các nhóm địa chỉ chia tải; hai địa chỉ cùng nhóm được coi là như nhau.
    fn agrees_with(&self, other: &Self, groups: &[Vec<IpAddr>]) -> bool {
        let same = self.hops.iter().zip(&other.hops).all(|pair| match pair {
            (Some(a), Some(b)) => a == b || groups.iter().any(|group| group.contains(a) && group.contains(b)),
            _ => true,
        });
        let past_end = |a: &Self, b: &Self| a.reached && b.hops.len() > a.hops.len();
        same && !past_end(self, other) && !past_end(other, self)
    }

    fn merge(&mut self, other: Self) {
        self.hops.resize(self.hops.len().max(other.hops.len()), None);
        for (mine, theirs) in self.hops.iter_mut().zip(other.hops) {
            *mine = mine.or(theirs);
        }
        self.reached |= other.reached;
    }

    fn into_route(self) -> Route {
        let hops = self.hops.into_iter().map(|addr| RouteHop { addr, others: Vec::new() });
        Route { hops: hops.collect(), reached: self.reached }
    }
}

impl Tracker {
    /// `baseline` là đường đã biết từ lần chạy trước.
    pub fn new(target: IpAddr, baseline: Option<Route>) -> Self {
        let baseline = baseline.filter(|route| !route.hops.is_empty());
        let end_rounds = if baseline.is_some() { SETTLED_ROUNDS } else { 0 };
        let hops = baseline.iter().flat_map(|route| &route.hops);
        let steady = hops.clone().map(|_| STEADY_ROUNDS).collect();
        let others = hops.enumerate().flat_map(|(hop, h)| h.others.iter().map(move |addr| (hop, *addr)));
        let rivals = others.map(|(hop, addr)| Rival { hop, addr, last_seen: 0, streak: 0, streak_since: 0 }).collect();
        Self { target, round: 0, route: baseline, end_rounds, steady, rivals, strangers: Vec::new(), candidate: None }
    }

    pub fn route(&self) -> Option<&Route> {
        self.route.as_ref()
    }

    /// Đang nghi ngờ có đường mới nhưng chưa đủ số vòng.
    pub fn is_unsure(&self) -> bool {
        self.candidate.is_some()
    }

    pub fn observe(&mut self, round: &Round) -> Observed {
        self.round += 1;
        let mut seen = Seen::new(round, self.target);
        let Some(mut route) = self.route.take() else {
            if seen.hops.is_empty() {
                return Observed::Steady;
            }
            self.steady = seen.hops.iter().map(|addr| addr.is_some().into()).collect();
            self.route = Some(seen.into_route());
            return Observed::Refined;
        };
        let before = route.clone();
        self.steady.resize(route.hops.len(), 0);
        self.settle_end(&mut route, &seen);
        for (hop, rounds) in self.steady.iter_mut().enumerate() {
            *rounds += u32::from(seen.at(hop).is_some() && seen.at(hop) == route.addr(hop));
        }
        let changed = self.follow_rivals(&mut route, &mut seen, round.at).or_else(|| self.weigh_strangers(&mut route, seen, round.at));
        self.rivals.retain(|rival| self.round - rival.last_seen <= FORGET_ROUNDS);
        self.note_rivals(&mut route);
        let refined = route != before;
        self.route = Some(route);
        match changed {
            Some(at) => {
                self.end_rounds = 0;
                Observed::Changed { at }
            }
            None if refined => Observed::Refined,
            None => Observed::Steady,
        }
    }

    /// Gói dừng đúng ở đích bị mất thì đích trông như ở xa hơn, cách một hop im lặng. Nếu gặp phải đúng lúc
    /// vừa biết đường này thì sửa lại, không phải đổi đường.
    fn settle_end(&mut self, route: &mut Route, seen: &Seen) {
        if !(route.reached && seen.reached) {
            return;
        }
        let (old, new) = (route.hops.len() - 1, seen.hops.len() - 1);
        if old == new {
            self.end_rounds = self.end_rounds.saturating_add(1);
        } else if new < old && self.end_rounds < SETTLED_ROUNDS && route.hops[new..old].iter().all(|hop| hop.addr.is_none()) {
            route.hops.drain(new..old);
            self.steady.drain(new..old);
        }
    }

    /// Theo dõi các địa chỉ phụ rồi thay chúng bằng địa chỉ quen thuộc trong `seen`,
    /// để phần còn lại chỉ phải xét địa chỉ lạ. Trả về thời điểm nếu có địa chỉ phụ chiếm hẳn hop.
    fn follow_rivals(&mut self, route: &mut Route, seen: &mut Seen, at: Millis) -> Option<Millis> {
        let end = route.hops.len();
        let destination_at = seen.reached.then(|| seen.hops.len() - 1);
        if let Some(hop) = destination_at
            && route.reached
            && hop >= end
            && seen.hops[end - 1..hop].iter().all(Option::is_none)
            && !self.rivals.iter().any(|r| (r.hop, r.addr) == (hop, self.target))
        {
            self.rivals.push(Rival { hop, addr: self.target, last_seen: self.round, streak: 0, streak_since: at });
        }
        for rival in &mut self.rivals {
            let answer = seen.at(rival.hop);
            if answer == Some(rival.addr) {
                if rival.streak == 0 {
                    rival.streak_since = at;
                }
                rival.streak += 1;
                rival.last_seen = self.round;
                seen.hops[rival.hop] = route.addr(rival.hop);
                seen.reached &= rival.addr != self.target;
            } else if answer.is_some() || (rival.addr == self.target && route.reached && destination_at == Some(end - 1)) {
                rival.streak = 0;
            }
        }
        if !seen.reached {
            seen.trim();
        }

        let winner = self.rivals.iter().find(|rival| rival.streak >= TAKEOVER_ROUNDS)?;
        let since = winner.streak_since;
        // Các hop khác đi cùng đường mới có thể thiếu vài lần trả lời nên chưa đủ số vòng.
        let (winners, rest) = std::mem::take(&mut self.rivals).into_iter().partition(|r| r.streak >= TAKEOVER_ROUNDS / 2);
        self.rivals = rest;
        for rival in winners {
            self.promote(route, rival);
        }
        self.strangers.clear();
        self.candidate = None;
        Some(since)
    }

    fn promote(&mut self, route: &mut Route, rival: Rival) {
        if rival.addr == self.target {
            if route.reached {
                // Đích chuyển ra xa hơn: chỗ cũ của nó giờ là một hop im lặng.
                route.hops.truncate(route.hops.len() - 1);
            }
            route.hops.resize(rival.hop, RouteHop::default());
            route.hops.push(RouteHop { addr: Some(self.target), others: Vec::new() });
            route.reached = true;
        } else if let Some(hop) = route.hops.get_mut(rival.hop)
            && let Some(previous) = hop.addr.replace(rival.addr)
        {
            // Chia tải có thể quay lại bất cứ lúc nào, nên vẫn nhớ địa chỉ cũ.
            self.rivals.push(Rival { addr: previous, last_seen: self.round, streak: 0, ..rival });
        }
    }

    /// Xét các địa chỉ lạ. Trả về thời điểm nếu chúng đủ chứng tỏ đã đổi đường.
    fn weigh_strangers(&mut self, route: &mut Route, seen: Seen, at: Millis) -> Option<Millis> {
        let old_end_answered = seen.reached && route.reached && seen.hops.len() == route.hops.len();
        for stranger in std::mem::take(&mut self.strangers) {
            let usual = route.addr(stranger.hop);
            let back_to_usual = if usual.is_some() { seen.at(stranger.hop) == usual } else { old_end_answered };
            if !back_to_usual {
                self.strangers.push(stranger);
                continue;
            }
            if self.candidate.as_ref().is_some_and(|c| c.seen.at(stranger.hop) == Some(stranger.addr)) {
                self.candidate = None;
            }
            let Stranger { hop, addr, last_seen } = stranger;
            self.rivals.push(Rival { hop, addr, last_seen, streak: 0, streak_since: at });
        }

        let claims = self.claims(route, &seen);
        if claims.is_empty() {
            // Khi đang nghi ngờ thì chưa biết hop mới trả lời thuộc về đường nào.
            if self.candidate.is_none() {
                fill(route, &seen);
            }
            return None;
        }
        let certain = claims.iter().any(|(hop, _)| self.is_steady(route, *hop));
        for (hop, addr) in claims {
            match self.strangers.iter_mut().find(|s| (s.hop, s.addr) == (hop, addr)) {
                Some(stranger) => stranger.last_seen = self.round,
                None => self.strangers.push(Stranger { hop, addr, last_seen: self.round }),
            }
        }
        let groups = self.balanced_groups(route);
        let candidate = match self.candidate.take() {
            Some(mut candidate) if candidate.seen.agrees_with(&seen, &groups) => {
                candidate.seen.merge(seen);
                candidate.rounds += 1;
                candidate.certain |= certain;
                candidate
            }
            _ => Candidate { since: at, rounds: 1, certain, seen },
        };
        if candidate.rounds < if candidate.certain { CONFIRM_ROUNDS } else { STEADY_ROUNDS } {
            self.candidate = Some(candidate);
            return None;
        }
        *route = candidate.seen.into_route();
        self.steady = vec![candidate.rounds; route.hops.len()];
        // Hop chia tải còn trên đường mới, dù đã dời sang vị trí khác, thì không phải nhận biết lại từ đầu.
        self.rivals.clear();
        for (hop, addr) in route.hops.iter().enumerate().filter_map(|(hop, h)| Some((hop, h.addr?))) {
            for other in groups.iter().filter(|group| group.contains(&addr)).flatten().filter(|other| **other != addr) {
                self.rivals.push(Rival { hop, addr: *other, last_seen: self.round, streak: 0, streak_since: at });
            }
        }
        self.strangers.clear();
        Some(candidate.since)
    }

    /// Những chỗ `seen` mâu thuẫn với đường hiện tại.
    fn claims(&self, route: &Route, seen: &Seen) -> Vec<(usize, IpAddr)> {
        let answers = seen.hops.iter().enumerate().filter_map(|(hop, addr)| Some((hop, (*addr)?)));
        let contradicts = |&(hop, addr): &(usize, IpAddr)| {
            let differs = route.addr(hop).is_some_and(|usual| usual != addr);
            let past_end = route.reached && hop >= route.hops.len();
            let ends_early = seen.reached && hop + 1 == seen.hops.len() && hop + 1 < route.hops.len();
            differs || past_end || ends_early
        };
        answers.filter(contradicts).collect()
    }

    /// Hop im lặng hoặc nằm ngoài đường thì không có gì để so; ở đó, điều bị nghi ngờ là chỗ của hop cuối.
    fn is_steady(&self, route: &Route, hop: usize) -> bool {
        let hop = if route.addr(hop).is_some() { hop } else { route.hops.len() - 1 };
        self.steady[hop] >= STEADY_ROUNDS && !self.rivals.iter().any(|rival| rival.hop == hop)
    }

    /// Mỗi nhóm gồm địa chỉ chính và các địa chỉ phụ của một hop.
    fn balanced_groups(&self, route: &Route) -> Vec<Vec<IpAddr>> {
        let others = |hop| self.rivals.iter().filter(move |r| r.hop == hop && r.addr != self.target).map(|r| r.addr);
        let group = |(hop, h): (usize, &RouteHop)| h.addr.into_iter().chain(others(hop)).collect::<Vec<_>>();
        route.hops.iter().enumerate().map(group).filter(|group| group.len() > 1).collect()
    }

    fn note_rivals(&self, route: &mut Route) {
        for (index, hop) in route.hops.iter_mut().enumerate() {
            hop.others = self.rivals.iter().filter(|r| r.hop == index && r.addr != self.target).map(|r| r.addr).collect();
        }
    }
}

/// Điền thêm các hop trước đây im lặng.
fn fill(route: &mut Route, seen: &Seen) {
    if seen.hops.len() > route.hops.len() {
        route.hops.resize(seen.hops.len(), RouteHop::default());
    }
    for (hop, addr) in route.hops.iter_mut().zip(&seen.hops) {
        hop.addr = hop.addr.or(*addr);
    }
    route.reached |= seen.reached;
}
