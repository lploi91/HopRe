//! Mất gói, độ trễ và chuỗi theo thời gian.

use crate::model::{HopResult, Millis, ReplyKind, Round};

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct HopStats {
    pub sent: u32,
    pub lost: u32,
    /// Độ trễ ở vòng cuối cùng; `None` nếu vòng đó bị mất.
    pub last_us: Option<u32>,
    pub avg_us: Option<u32>,
    pub min_us: Option<u32>,
    pub max_us: Option<u32>,
    /// Chênh lệch trung bình giữa hai lần trả lời liền nhau.
    pub jitter_us: Option<u32>,
}

impl HopStats {
    /// 0 tới 1.
    pub fn loss(&self) -> f32 {
        if self.sent == 0 { 0.0 } else { self.lost as f32 / self.sent as f32 }
    }
}

/// Trả lời của từng hop. Router báo "không tới được" thay cho các hop phía sau nó,
/// nên lời báo đến từ router của hop trước không phải là trả lời của hop này.
pub(crate) fn answers(round: &Round) -> impl Iterator<Item = Option<u32>> {
    let mut previous = None;
    round.hops.iter().map(move |hop| {
        let HopResult::Reply { from, rtt_us, kind } = *hop else { return None };
        let speaks_for_itself = kind != ReplyKind::Unreachable || previous != Some(from);
        previous = Some(from);
        speaks_for_itself.then_some(rtt_us)
    })
}

/// Cộng dồn từng vòng, để không phải giữ mọi vòng trong bộ nhớ.
#[derive(Default)]
pub struct Tally {
    hops: Vec<HopTally>,
}

#[derive(Clone, Copy, Default)]
struct HopTally {
    bucket: Bucket,
    last_us: Option<u32>,
    last_answer_us: Option<u32>,
    changes: u32,
    change_sum_us: u64,
}

impl HopTally {
    fn add(&mut self, answer: Option<u32>) {
        self.bucket.add(answer);
        self.last_us = answer;
        if let Some(rtt) = answer
            && let Some(last) = self.last_answer_us.replace(rtt)
        {
            self.changes += 1;
            self.change_sum_us += u64::from(last.abs_diff(rtt));
        }
    }

    fn jitter_us(&self) -> Option<u32> {
        (self.changes > 0).then(|| (self.change_sum_us / u64::from(self.changes)) as u32)
    }

    /// Lấy ra số đo từ lần lấy trước. Lần trả lời cuối vẫn được nhớ, vì độ dao động tính cả qua ranh giới hai phút.
    fn take(&mut self) -> Digest {
        let digest = Digest { bucket: self.bucket, jitter_us: self.jitter_us() };
        *self = Self { last_answer_us: self.last_answer_us, ..Self::default() };
        digest
    }

    fn add_digest(&mut self, digest: &Digest) {
        let answered = digest.bucket.sent - digest.bucket.lost;
        self.bucket.merge(&digest.bucket);
        self.last_us = digest.bucket.avg_us();
        if let Some(jitter) = digest.jitter_us {
            self.changes += answered;
            self.change_sum_us += u64::from(jitter) * u64::from(answered);
        }
    }
}

impl Tally {
    fn grow(&mut self, hops: usize) {
        if self.hops.len() < hops {
            self.hops.resize(hops, HopTally::default());
        }
    }

    pub fn add(&mut self, round: &Round) {
        self.grow(round.hops.len());
        self.hops.iter_mut().zip(answers(round)).for_each(|(hop, answer)| hop.add(answer));
    }

    pub fn add_minute(&mut self, minute: &Minute) {
        self.grow(minute.hops.len());
        self.hops.iter_mut().zip(&minute.hops).for_each(|(hop, digest)| hop.add_digest(digest));
    }

    /// Phần tử 0 là hop 1.
    pub fn finish(&self) -> Vec<HopStats> {
        let finish = |hop: &HopTally| {
            let answered = hop.bucket.avg_us().is_some();
            HopStats {
                sent: hop.bucket.sent,
                lost: hop.bucket.lost,
                last_us: hop.last_us,
                avg_us: hop.bucket.avg_us(),
                min_us: answered.then_some(hop.bucket.min_us),
                max_us: answered.then_some(hop.bucket.max_us),
                jitter_us: hop.jitter_us(),
            }
        };
        self.hops.iter().map(finish).collect()
    }
}

pub const MINUTE: Millis = 60_000;

/// Số đo của một hop trong một phút.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Digest {
    pub bucket: Bucket,
    /// Chênh lệch trung bình giữa hai lần trả lời liền nhau.
    pub jitter_us: Option<u32>,
}

/// Tóm tắt một phút đo, giữ được lâu hơn nhiều so với từng vòng đo.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Minute {
    /// Đầu phút.
    pub at: Millis,
    /// Đích có số đo riêng, theo nó kể cả khi nó sang số thứ tự khác.
    pub destination: Digest,
    /// `hops[0]` là hop 1.
    pub hops: Vec<Digest>,
}

/// Gom các vòng đo liền nhau thành từng phút.
#[derive(Default)]
pub struct Minutes {
    at: Option<Millis>,
    destination: HopTally,
    hops: Tally,
}

impl Minutes {
    /// Trả về phút vừa xong, nếu vòng này mở đầu một phút khác.
    pub fn add(&mut self, round: &Round) -> Option<Minute> {
        let at = round.at.div_euclid(MINUTE) * MINUTE;
        let finished = if self.at == Some(at) { None } else { self.finish() };
        self.at = Some(at);
        self.destination.add(round.destination_rtt());
        self.hops.add(round);
        finished
    }

    pub fn finish(&mut self) -> Option<Minute> {
        let at = self.at.take()?;
        let mut hops: Vec<Digest> = self.hops.hops.iter_mut().map(HopTally::take).collect();
        hops.truncate(hops.iter().rposition(|hop| hop.bucket.sent > 0).map_or(0, |last| last + 1));
        Some(Minute { at, destination: self.destination.take(), hops })
    }
}

pub fn hop_stats<'a>(rounds: impl IntoIterator<Item = &'a Round>) -> Vec<HopStats> {
    let mut tally = Tally::default();
    rounds.into_iter().for_each(|round| tally.add(round));
    tally.finish()
}

/// Phần mất gói kéo dài tới tận đích. Hop giữa mất nhiều mà các hop sau không mất
/// thì chỉ là router đó lười trả lời, không phải mất gói thật.
pub fn carried_loss(stats: &[HopStats]) -> Vec<f32> {
    let mut floor = 1.0_f32;
    let mut carried: Vec<_> = stats
        .iter()
        .rev()
        .map(|hop| {
            floor = floor.min(hop.loss());
            floor
        })
        .collect();
    carried.reverse();
    carried
}

/// Các lần đo rơi vào cùng một đoạn thời gian.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Bucket {
    pub sent: u32,
    pub lost: u32,
    pub min_us: u32,
    pub max_us: u32,
    pub sum_us: u64,
}

impl Bucket {
    pub fn avg_us(&self) -> Option<u32> {
        let answered = self.sent - self.lost;
        (answered > 0).then(|| (self.sum_us / u64::from(answered)) as u32)
    }

    /// Một lần đo duy nhất; `None` là mất.
    pub fn of(answer: Option<u32>) -> Self {
        let mut bucket = Self::default();
        bucket.add(answer);
        bucket
    }

    fn add(&mut self, answer: Option<u32>) {
        if let Some(rtt) = answer {
            self.min_us = if self.sent == self.lost { rtt } else { self.min_us.min(rtt) };
            self.max_us = self.max_us.max(rtt);
            self.sum_us += u64::from(rtt);
        } else {
            self.lost += 1;
        }
        self.sent += 1;
    }

    pub fn total(buckets: &[Self]) -> Self {
        let mut total = Self::default();
        buckets.iter().for_each(|bucket| total.merge(bucket));
        total
    }

    pub fn merge(&mut self, other: &Self) {
        let answered = |bucket: &Self| bucket.sent > bucket.lost;
        if answered(other) {
            self.min_us = if answered(self) { self.min_us.min(other.min_us) } else { other.min_us };
            self.max_us = self.max_us.max(other.max_us);
            self.sum_us += other.sum_us;
        }
        self.sent += other.sent;
        self.lost += other.lost;
    }
}

#[derive(Clone, Debug)]
pub struct Series {
    pub from: Millis,
    pub to: Millis,
    /// `hops[0]` là hop 1.
    pub hops: Vec<Vec<Bucket>>,
    pub destination: Vec<Bucket>,
}

impl Series {
    pub fn new(from: Millis, to: Millis, buckets: usize) -> Self {
        Self { from, to, hops: Vec::new(), destination: vec![Bucket::default(); buckets] }
    }

    pub fn add(&mut self, round: &Round) {
        let Some(index) = self.index(round.at, round.hops.len()) else { return };
        self.destination[index].add(round.destination_rtt());
        for (hop, answer) in self.hops.iter_mut().zip(answers(round)) {
            hop[index].add(answer);
        }
    }

    pub fn add_minute(&mut self, minute: &Minute) {
        let Some(index) = self.index(minute.at, minute.hops.len()) else { return };
        self.destination[index].merge(&minute.destination.bucket);
        for (hop, digest) in self.hops.iter_mut().zip(&minute.hops) {
            hop[index].merge(&digest.bucket);
        }
    }

    /// Đoạn chứa `at`, sau khi đã có đủ chỗ cho `hops` hop.
    fn index(&mut self, at: Millis, hops: usize) -> Option<usize> {
        if !(self.from..self.to).contains(&at) {
            return None;
        }
        let buckets = self.destination.len();
        while self.hops.len() < hops {
            self.hops.push(vec![Bucket::default(); buckets]);
        }
        Some(((at - self.from) * buckets as Millis / (self.to - self.from)) as usize)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::model::{HopResult, ReplyKind};
    use crate::route::testing::{DEST, round};

    /// Một vòng có đúng một hop là đích, trễ `ms`; `None` là mất.
    fn single(at: Millis, ms: Option<u32>) -> Round {
        let hop = ms.map_or(HopResult::Lost, |ms| HopResult::Reply { from: DEST, rtt_us: ms * 1000, kind: ReplyKind::Destination });
        Round { at, hops: vec![hop] }
    }

    #[test]
    fn loss_and_latency() {
        let rounds = [single(0, Some(10)), single(1, None), single(2, Some(30)), single(3, Some(20))];
        let stats = hop_stats(&rounds);
        assert_eq!(stats.len(), 1);
        assert_eq!((stats[0].sent, stats[0].lost), (4, 1));
        assert_eq!(stats[0].loss(), 0.25);
        assert_eq!((stats[0].min_us, stats[0].avg_us, stats[0].max_us), (Some(10_000), Some(20_000), Some(30_000)));
        assert_eq!(stats[0].last_us, Some(20_000));
    }

    #[test]
    fn jitter_is_mean_change_between_answers() {
        let rounds = [single(0, Some(10)), single(1, None), single(2, Some(30)), single(3, Some(20))];
        assert_eq!(hop_stats(&rounds)[0].jitter_us, Some(15_000));
        assert_eq!(hop_stats(&rounds[..1])[0].jitter_us, None);
    }

    #[test]
    fn hop_that_just_lost_a_packet_has_no_current_latency() {
        assert_eq!(hop_stats(&[single(0, Some(10)), single(1, None)])[0].last_us, None);
    }

    #[test]
    fn unreachable_report_counts_as_loss() {
        let stats = hop_stats(&[round(0, "1 !1")]);
        assert_eq!((stats[0].lost, stats[1].lost), (0, 1));
        assert_eq!(stats[1].avg_us, None);
    }

    #[test]
    fn router_that_refuses_is_itself_alive() {
        let stats = hop_stats(&[round(0, "!1 * *"), round(1, "1 !2 *")]);
        assert_eq!(stats.iter().map(|hop| hop.lost).collect::<Vec<_>>(), [0, 1, 2]);
        let mut series = Series::new(0, 1, 1);
        series.add(&round(0, "1 !2 !2"));
        assert_eq!(series.hops.iter().map(|hop| hop[0].lost).collect::<Vec<_>>(), [0, 0, 1]);
    }

    #[test]
    fn nothing_measured_is_not_loss() {
        assert_eq!(HopStats::default().loss(), 0.0);
        assert_eq!(hop_stats(&[]), []);
    }

    fn with_loss(percent: &[u32]) -> Vec<HopStats> {
        percent.iter().map(|&lost| HopStats { sent: 100, lost, ..HopStats::default() }).collect()
    }

    #[test]
    fn loss_that_stops_midway_is_not_carried() {
        assert_eq!(carried_loss(&with_loss(&[0, 50, 100, 0])), [0.0, 0.0, 0.0, 0.0]);
    }

    #[test]
    fn destination_loss_is_carried_back() {
        assert_eq!(carried_loss(&with_loss(&[0, 50, 20, 20])), [0.0, 0.2, 0.2, 0.2]);
    }

    fn minutes(rounds: &[Round]) -> Vec<Minute> {
        let mut minutes = Minutes::default();
        let mut finished: Vec<_> = rounds.iter().filter_map(|round| minutes.add(round)).collect();
        finished.extend(minutes.finish());
        finished
    }

    #[test]
    fn minute_digest_matches_its_rounds() {
        let first = [single(MINUTE, Some(10)), single(MINUTE + 20_000, None), single(2 * MINUTE - 1, Some(30))];
        let second = [single(2 * MINUTE, Some(5))];
        let digests = minutes(&[&first[..], &second[..]].concat());
        assert_eq!(digests.iter().map(|minute| minute.at).collect::<Vec<_>>(), [MINUTE, 2 * MINUTE]);
        let expected = Bucket { sent: 3, lost: 1, min_us: 10_000, max_us: 30_000, sum_us: 40_000 };
        assert_eq!((digests[0].hops[0].bucket, digests[0].destination.bucket), (expected, expected));
        assert_eq!(digests[1].hops[0].bucket.sent, 1);
        assert_eq!(minutes(&[]), []);
    }

    #[test]
    fn jitter_continues_across_minutes() {
        // Mỗi phút một vòng thì hai lần trả lời liền nhau luôn nằm ở hai phút khác nhau.
        let digests = minutes(&[single(0, Some(10)), single(MINUTE, Some(30)), single(2 * MINUTE, Some(25))]);
        assert_eq!(digests.iter().map(|minute| minute.hops[0].jitter_us).collect::<Vec<_>>(), [None, Some(20_000), Some(5_000)]);
    }

    #[test]
    fn destination_digest_follows_the_destination_when_it_moves() {
        let digests = minutes(&[round(0, "1 2 D"), round(1000, "1 D"), round(2000, "1 *")]);
        assert_eq!((digests[0].destination.bucket.sent, digests[0].destination.bucket.lost), (3, 1));
        assert_eq!(digests[0].hops.iter().map(|hop| hop.bucket.sent).collect::<Vec<_>>(), [3, 3, 1]);
    }

    #[test]
    fn statistics_of_minutes_equal_statistics_of_rounds() {
        let rounds: Vec<_> = (0..300).map(|i| single(i * 1000, (i % 7 != 0).then_some(10 + (i as u32 * 13) % 40))).collect();
        let exact = hop_stats(&rounds)[0];
        let (mut tally, mut series) = (Tally::default(), Series::new(0, 5 * MINUTE, 1));
        for minute in minutes(&rounds) {
            tally.add_minute(&minute);
            series.add_minute(&minute);
        }
        let stats = tally.finish()[0];
        assert_eq!((stats.sent, stats.lost, stats.min_us, stats.max_us), (exact.sent, exact.lost, exact.min_us, exact.max_us));
        assert_eq!(stats.avg_us, exact.avg_us);
        assert!(stats.jitter_us.unwrap().abs_diff(exact.jitter_us.unwrap()) < 100, "{stats:?} so với {exact:?}");
        assert_eq!(series.destination[0].sent, 300);
        assert_eq!(series.hops[0][0].avg_us(), exact.avg_us);
    }

    #[test]
    fn hop_that_was_not_asked_keeps_its_numbers() {
        let mut tally = Tally::default();
        minutes(&[round(0, "1 2 D"), round(MINUTE, "1 D")]).iter().for_each(|minute| tally.add_minute(minute));
        assert_eq!(tally.finish()[2].last_us, Some(10_000), "hop 3 không được hỏi ở phút sau");
    }

    #[test]
    fn buckets_split_time_evenly() {
        let mut series = Series::new(0, 1000, 10);
        for (at, ms) in [(0, Some(10)), (99, Some(30)), (100, None), (999, Some(5))] {
            series.add(&single(at, ms));
        }
        let hop = &series.hops[0];
        assert_eq!(hop.len(), 10);
        assert_eq!(hop[0], Bucket { sent: 2, lost: 0, min_us: 10_000, max_us: 30_000, sum_us: 40_000 });
        assert_eq!(hop[0].avg_us(), Some(20_000));
        assert_eq!((hop[1].sent, hop[1].lost, hop[1].avg_us()), (1, 1, None));
        assert_eq!(hop[9].sent, 1);
        assert_eq!(series.destination, *hop);
    }

    #[test]
    fn rounds_outside_the_range_are_ignored() {
        let mut series = Series::new(1000, 2000, 10);
        for at in [999, 2000, 5000] {
            series.add(&single(at, Some(1)));
        }
        assert!(series.destination.iter().all(|b| b.sent == 0));
    }

    #[test]
    fn destination_series_follows_the_destination_when_it_moves() {
        let mut series = Series::new(0, 2000, 2);
        series.add(&round(0, "1 2 D"));
        series.add(&round(1000, "1 D"));
        assert_eq!(series.destination[1].avg_us(), Some(10_000));
        assert_eq!(series.hops[2][1].sent, 0);
    }
}
