//! Nhận ra sự việc từ các số đo. Ở đây chỉ có quy tắc, không đụng tới đĩa hay mạng.

use super::{Limit, News, OVER, Rules, Topic};
use crate::format::{self, MINUTE};
use crate::lang::{Lang, with_lang};
use crate::model::{Millis, Port, Round};
use crate::net::port::Outcome;
use std::collections::VecDeque;

/// Hỏng chừng này lần liền thì mới tính là hỏng.
pub const STREAK: u32 = 3;
/// Vừa bắt đầu theo dõi mà chưa được lần nào thì đợi chừng này: máy vừa bật hoặc vừa ngủ dậy thường chưa có mạng ngay.
pub const SETTLE: Millis = 30_000;
/// Hai lần đo cách nhau hơn mức này thì coi như đã ngừng theo dõi một lúc.
const LEAST_BREAK: Millis = 60_000;

/// Kết quả một lần thử.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Signal {
    Good,
    Bad,
    /// Không có gì chứng tỏ là hỏng, cũng không chắc là được.
    Unsure,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Turn {
    /// Hỏng từ lần hỏng đầu tiên trong chuỗi.
    Down {
        since: Millis,
    },
    Up {
        at: Millis,
    },
}

/// Đang được hay đang hỏng, xét qua nhiều lần thử để một lần trục trặc không thành báo động.
#[derive(Clone, Debug)]
pub struct Switch {
    /// Thứ này từng được. Chưa từng thì im lặng không có nghĩa là hỏng.
    worked: bool,
    down: bool,
    /// Bắt đầu theo dõi lúc này và chưa được lần nào.
    settling: Option<Millis>,
    /// Chuỗi kết quả giống nhau gần nhất: loại, từ lúc nào, mấy lần.
    streak: Option<(Signal, Millis, u32)>,
}

impl Switch {
    pub fn new(worked: bool) -> Self {
        Self { worked, down: false, settling: None, streak: None }
    }

    pub fn is_down(&self) -> bool {
        self.down
    }

    /// Lần thử gần nhất là được.
    fn is_good(&self) -> bool {
        matches!(self.streak, Some((Signal::Good, ..)))
    }

    /// Đã được ít nhất một lần từ khi bắt đầu theo dõi, và không đang hỏng.
    fn is_up(&self) -> bool {
        self.streak.is_some() && self.settling.is_none() && !self.down
    }

    /// Vừa hỏng, chưa đủ lần để kết luận.
    pub fn is_suspect(&self) -> bool {
        !self.down && matches!(self.streak, Some((Signal::Bad, ..)))
    }

    pub fn observe(&mut self, at: Millis, signal: Signal) -> Option<Turn> {
        let (since, count) = match self.streak {
            Some((kind, since, count)) if kind == signal => (since, count + 1),
            _ => (at, 1),
        };
        if self.streak.is_none() {
            self.settling = Some(at);
        }
        self.streak = Some((signal, since, count));
        match signal {
            Signal::Good => {
                (self.worked, self.settling) = (true, None);
                std::mem::take(&mut self.down).then_some(Turn::Up { at })
            }
            Signal::Unsure if self.down && count >= STREAK => {
                self.down = false;
                Some(Turn::Up { at: since })
            }
            Signal::Bad if !self.down && self.worked && count >= STREAK && self.settling.is_none_or(|start| at - start >= SETTLE) => {
                self.down = true;
                Some(Turn::Down { since })
            }
            _ => None,
        }
    }

    /// Ngừng theo dõi một lúc, nên không biết trong lúc đó thế nào.
    pub fn restart(&mut self) {
        *self = Self::new(self.worked);
    }
}

/// So trung bình của các số đo gần nhất với một mức. Mức tính theo phần nghìn của đơn vị trong [`Limit`].
#[derive(Clone, Debug)]
struct Gauge {
    topic: Topic,
    /// Xét các số đo trong chừng này gần nhất, và phải có ít nhất chừng này số đo.
    span: Millis,
    least: usize,
    limit: Limit,
    is_over: bool,
    readings: VecDeque<(Millis, u32)>,
}

impl Gauge {
    fn new(topic: Topic, span: Millis, least: usize) -> Self {
        Self { topic, span, least, limit: Limit { on: false, value: 0 }, is_over: false, readings: VecDeque::new() }
    }

    fn add(&mut self, at: Millis, value: u32, interval: Millis) {
        if !self.limit.on {
            return;
        }
        self.readings.push_back((at, value));
        // Đo thưa thì phải nhìn lại xa hơn mới đủ số lần đo; thêm hai nhịp phòng khi mất vài gói.
        let oldest = at - self.span.max((self.least as Millis + 2) * interval);
        while self.readings.front().is_some_and(|(at, _)| *at <= oldest) {
            self.readings.pop_front();
        }
    }

    /// Hết khi xuống dưới 90% của mức, để số đo lượn quanh mức không thành nhiều sự việc.
    fn judge(&mut self, at: Millis) -> Option<News> {
        if !self.limit.on || self.readings.len() < self.least {
            return None;
        }
        let sum: u64 = self.readings.iter().map(|(_, value)| u64::from(*value)).sum();
        let average = sum / self.readings.len() as u64;
        let limit = u64::from(self.limit.value) * 1000;
        let topic = self.topic;
        if !self.is_over && average > limit {
            self.is_over = true;
            return Some(News::Started { topic, first: at, detail: self.words(average as u32) });
        }
        let is_over = self.is_over && average * 10 >= limit * 9;
        (std::mem::replace(&mut self.is_over, is_over) && !is_over).then_some(News::Ended { topic, last: at })
    }

    /// Đã đủ số đo để biết là đang dưới mức.
    fn is_fine(&self) -> bool {
        !self.is_over && self.readings.len() >= self.least
    }

    fn words(&self, average: u32) -> String {
        with_lang(Lang::Vi, || match self.topic {
            Topic::Loss => format!("{}{OVER}{}%", format::percent(average as f32 / 100_000.0), self.limit.value),
            _ => format!("{} ms{OVER}{} ms", format::ms(average), self.limit.value),
        })
    }

    fn stop(&mut self, last: Millis) -> Option<News> {
        self.readings.clear();
        std::mem::take(&mut self.is_over).then_some(News::Lost { topic: self.topic, last })
    }

    fn set(&mut self, limit: Limit, now: Millis) -> Option<News> {
        self.limit = limit;
        if limit.on { None } else { self.stop(now) }
    }
}

/// Theo dõi các vòng đo của một đích.
#[derive(Clone, Debug)]
pub struct Watch {
    interval: Millis,
    latest: Option<Millis>,
    ping: Switch,
    slow: Gauge,
    loss: Gauge,
}

impl Watch {
    /// `answered`: đích này từng trả lời ping.
    pub fn new(interval: Millis, answered: bool) -> Self {
        let (slow, loss) = (Gauge::new(Topic::Slow, MINUTE, 10), Gauge::new(Topic::Loss, 5 * MINUTE, 20));
        Self { interval, latest: None, ping: Switch::new(answered), slow, loss }
    }

    pub fn set_rules(&mut self, rules: &Rules) -> Vec<News> {
        let now = self.latest.unwrap_or_default();
        [self.slow.set(rules.slow, now), self.loss.set(rules.loss, now)].into_iter().flatten().collect()
    }

    pub fn set_interval(&mut self, interval: Millis) {
        self.interval = interval;
    }

    pub fn round(&mut self, round: &Round) -> Vec<News> {
        let mut news = if had_a_break(self.latest, round.at, self.interval) { self.stop() } else { Vec::new() };
        self.latest = Some(round.at);
        let rtt = round.destination_rtt();
        match self.ping.observe(round.at, if rtt.is_some() { Signal::Good } else { Signal::Bad }) {
            Some(Turn::Down { since }) => {
                // Mất hẳn rồi thì thôi nói tới chậm hay mất gói; có lại thì xét từ đầu.
                news.extend(self.slow.stop(since));
                news.extend(self.loss.stop(since));
                news.push(News::Started { topic: Topic::Ping, first: since, detail: String::new() });
            }
            Some(Turn::Up { at }) => news.push(News::Ended { topic: Topic::Ping, last: at }),
            None => {}
        }
        if self.ping.is_up() {
            self.loss.add(round.at, if rtt.is_none() { 100_000 } else { 0 }, self.interval);
            if let Some(rtt_us) = rtt {
                self.slow.add(round.at, rtt_us, self.interval);
                // Vừa mất một gói thì đợi thêm, vì có thể là sắp mất kết nối.
                news.extend(self.slow.judge(round.at));
                news.extend(self.loss.judge(round.at));
            }
        }
        news
    }

    /// Theo những vòng đo gần nhất thì điều này đang bình thường.
    pub fn is_fine(&self, topic: Topic) -> bool {
        match topic {
            Topic::Ping => self.ping.is_good(),
            Topic::Slow => self.slow.is_fine(),
            Topic::Loss => self.loss.is_fine(),
            Topic::Port(_) | Topic::Route => false,
        }
    }

    /// Thôi theo dõi. Những sự việc còn dang dở được tính tới vòng đo cuối cùng.
    pub fn stop(&mut self) -> Vec<News> {
        let last = self.latest.unwrap_or_default();
        let ping = self.ping.is_down().then_some(News::Lost { topic: Topic::Ping, last });
        self.ping.restart();
        [ping, self.slow.stop(last), self.loss.stop(last)].into_iter().flatten().collect()
    }
}

/// Từ lần đo trước tới `at` đã lâu tới mức coi như ngừng theo dõi một lúc, ví dụ vì máy ngủ.
fn had_a_break(latest: Option<Millis>, at: Millis, interval: Millis) -> bool {
    latest.is_some_and(|latest| at - latest > LEAST_BREAK.max(5 * interval))
}

/// Theo dõi một cổng của đích.
#[derive(Clone, Debug)]
pub struct PortWatch {
    port: Port,
    /// Từng có trả lời. Cổng UDP chưa trả lời bao giờ thì im lặng không có nghĩa là hỏng.
    answers: bool,
    latest: Option<Millis>,
    switch: Switch,
}

impl PortWatch {
    pub fn new(port: Port, answers: bool) -> Self {
        // Người dùng muốn canh cổng này, nên bị từ chối ngay từ đầu cũng là hỏng.
        Self { port, answers, latest: None, switch: Switch::new(true) }
    }

    pub fn answers(&self) -> bool {
        self.answers
    }

    pub fn is_down(&self) -> bool {
        self.switch.is_down()
    }

    pub fn is_fine(&self) -> bool {
        self.switch.is_good()
    }

    /// Cần thử lại sớm để biết chắc.
    pub fn is_suspect(&self) -> bool {
        self.switch.is_suspect()
    }

    pub fn observe(&mut self, at: Millis, outcome: &Outcome) -> Vec<News> {
        let mut news = if had_a_break(self.latest, at, 0) { self.stop() } else { Vec::new() };
        self.latest = Some(at);
        let is_mute = matches!(self.port, Port::Udp(_)) && !self.answers;
        let signal = match outcome {
            Outcome::Open { .. } => Signal::Good,
            Outcome::Silent | Outcome::Failed(_) if is_mute => Signal::Unsure,
            _ => Signal::Bad,
        };
        self.answers |= signal == Signal::Good;
        let topic = Topic::Port(self.port);
        news.extend(self.switch.observe(at, signal).map(|turn| match turn {
            Turn::Down { since } => News::Started { topic, first: since, detail: outcome.fault() },
            Turn::Up { at } => News::Ended { topic, last: at },
        }));
        news
    }

    /// Thôi theo dõi.
    pub fn stop(&mut self) -> Vec<News> {
        let last = self.latest.unwrap_or_default();
        let unfinished = self.is_down().then_some(News::Lost { topic: Topic::Port(self.port), last });
        self.switch.restart();
        unfinished.into_iter().collect()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::model::{HopResult, ReplyKind};
    use crate::route::testing::{DEST, round};

    /// Các lần thử cách nhau 5 giây: `o` là được, `x` là hỏng, `?` là không rõ. Trả về các lần chuyển, tính theo số thứ tự.
    fn turns(switch: &mut Switch, text: &str) -> Vec<(usize, Turn)> {
        let signal = |symbol| match symbol {
            'o' => Signal::Good,
            'x' => Signal::Bad,
            _ => Signal::Unsure,
        };
        let step = |index: usize| index as Millis * 5000;
        text.chars().enumerate().filter_map(|(index, symbol)| Some((index, switch.observe(step(index), signal(symbol))?))).collect()
    }
    const fn down(since: Millis) -> Turn {
        Turn::Down { since: since * 5000 }
    }
    const fn up(at: Millis) -> Turn {
        Turn::Up { at: at * 5000 }
    }

    #[test]
    fn three_losses_in_a_row_are_an_outage() {
        let seen = |text| turns(&mut Switch::new(true), text);
        assert_eq!(seen("oxxoxxoxo"), []);
        assert_eq!(seen("ooxxxxxoo"), [(4, down(2)), (7, up(7))], "tính từ lần hỏng đầu tiên, và hết ngay khi được một lần");
        assert_eq!(seen("oxxxoxxxo"), [(3, down(1)), (4, up(4)), (7, down(5)), (8, up(8))]);
    }

    #[test]
    fn never_answered_is_not_an_outage() {
        assert_eq!(turns(&mut Switch::new(false), "xxxxxxxxxxxxxxxx"), []);
        assert_eq!(turns(&mut Switch::new(false), "xxxxoxxx"), [(7, down(5))]);
    }

    #[test]
    fn starting_without_network_is_given_time() {
        assert_eq!(turns(&mut Switch::new(true), "xxxxxoo"), [], "25 giây đầu chưa có mạng thì chưa vội báo");
        assert_eq!(turns(&mut Switch::new(true), "xxxxxxxxo"), [(6, down(0)), (8, up(8))], "quá 30 giây thì là hỏng thật");
    }

    #[test]
    fn uncertain_answers_end_an_outage_slowly() {
        assert_eq!(turns(&mut Switch::new(true), "oxxx??x???"), [(3, down(1)), (9, up(7))]);
        assert_eq!(turns(&mut Switch::new(true), "o????x?xx"), []);
    }

    fn watch(watch: &mut Watch, times: &[(Millis, &str)]) -> Vec<News> {
        times.iter().flat_map(|(at, text)| watch.round(&round(at * 1000, text))).collect()
    }

    #[test]
    fn sleeping_during_an_outage_ends_it_without_a_recovery() {
        let mut target = Watch::new(2500, true);
        let before = [(0, "1 D"), (3, "1 *"), (6, "1 *"), (9, "1 *"), (12, "1 *")];
        let started = News::Started { topic: Topic::Ping, first: 3000, detail: String::new() };
        assert_eq!(watch(&mut target, &before), [started]);
        assert_eq!(watch(&mut target, &[(4000, "* *")]), [News::Lost { topic: Topic::Ping, last: 12_000 }]);
        assert_eq!(watch(&mut target, &[(4003, "* *"), (4006, "* *"), (4009, "1 D")]), [], "mới ngủ dậy thì mạng chưa kịp lên");
    }

    #[test]
    fn slow_pace_is_not_a_break() {
        let mut target = Watch::new(60_000, true);
        let times = [(0, "D"), (61, "*"), (122, "*"), (183, "*"), (244, "D")];
        let ping = Topic::Ping;
        let news = [News::Started { topic: ping, first: 61_000, detail: String::new() }, News::Ended { topic: ping, last: 244_000 }];
        assert_eq!(watch(&mut target, &times), news);
        assert_eq!(target.stop(), []);
    }

    /// Đích có đặt mức độ trễ 100 ms và mức mất gói 10%, đo mỗi `interval` ms.
    fn strict(interval: Millis) -> Watch {
        let mut watch = Watch::new(interval, true);
        let (slow, loss) = (Limit { on: true, value: 100 }, Limit { on: true, value: 10 });
        assert_eq!(watch.set_rules(&Rules { slow, loss, ..Rules::default() }), []);
        watch
    }

    /// Đo `count` lần cách nhau 5 giây, bắt đầu từ giây `start`. `rtt` nhận số thứ tự, trả về số ms, 0 là mất gói.
    fn measure(watch: &mut Watch, start: Millis, count: Millis, rtt: impl Fn(Millis) -> u32) -> Vec<News> {
        let one = |index: Millis| match rtt(index) {
            0 => HopResult::Lost,
            ms => HopResult::Reply { from: DEST, rtt_us: ms * 1000, kind: ReplyKind::Destination },
        };
        (0..count).flat_map(|index| watch.round(&Round { at: (start + index * 5) * 1000, hops: vec![one(index)] })).collect()
    }

    fn began(topic: Topic, second: Millis, detail: &str) -> News {
        News::Started { topic, first: second * 1000, detail: detail.into() }
    }

    #[test]
    fn slow_minute_alarms_and_recovers_below_ninety_percent() {
        let mut target = strict(5000);
        assert_eq!(measure(&mut target, 0, 24, |_| 100), [], "bằng mức thì chưa quá");
        // Phút gần nhất có 12 lần đo; lần đầu 130 ms đã kéo trung bình lên 102,5.
        assert_eq!(measure(&mut target, 120, 12, |_| 130), [began(Topic::Slow, 120, "102,5 ms, quá mức 100 ms")]);
        assert_eq!(measure(&mut target, 180, 24, |_| 90), [], "đúng 90% của mức thì chưa hết");
        let news = measure(&mut target, 300, 24, |_| 40);
        assert_eq!(news, [News::Ended { topic: Topic::Slow, last: 300_000 }]);
    }

    #[test]
    fn fine_needs_proof() {
        let mut target = strict(5000);
        let fine = |target: &Watch| [Topic::Ping, Topic::Slow, Topic::Loss].map(|topic| target.is_fine(topic));
        assert_eq!(fine(&target), [false; 3], "chưa đo thì chưa biết");
        measure(&mut target, 0, 9, |_| 50);
        assert_eq!(fine(&target), [true, false, false], "chưa đủ số đo để nói về độ trễ");
        measure(&mut target, 45, 11, |_| 50);
        assert_eq!(fine(&target), [true; 3]);
        measure(&mut target, 100, 24, |_| 300);
        assert_eq!(fine(&target), [true, false, true]);
        measure(&mut target, 220, 1, |_| 0);
        assert!(!target.is_fine(Topic::Ping), "vừa mất một gói");
        assert!(!target.is_fine(Topic::Port(Port::Tcp(80))) && !target.is_fine(Topic::Route));

        let mut web = PortWatch::new(Port::Tcp(443), false);
        assert!(!web.is_fine());
        port(&mut web, 0, "o");
        assert!(web.is_fine());
        port(&mut web, 10, "x");
        assert!(!web.is_fine());
    }

    #[test]
    fn one_spike_is_not_slow() {
        assert_eq!(measure(&mut strict(5000), 0, 60, |index| if index == 30 { 900 } else { 20 }), []);
        assert_eq!(measure(&mut strict(5000), 0, 9, |_| 900), [], "chưa đủ 10 lần đo");
    }

    #[test]
    fn loss_alarms_after_enough_rounds() {
        let news = measure(&mut strict(5000), 0, 100, |index| if index % 5 == 1 { 0 } else { 20 });
        // Lần thứ 20 (giây 95) là lần đầu đủ số lần đo: mất 4 trong 20.
        assert_eq!(news, [began(Topic::Loss, 95, "20%, quá mức 10%")]);
        let mut target = strict(5000);
        assert_eq!(measure(&mut target, 0, 20, |index| if index < 18 { 20 } else { 0 }), [], "mất 2 trong 20 là đúng 10%");
        assert_eq!(measure(&mut target, 100, 60, |_| 20), []);
    }

    #[test]
    fn loss_ends_when_the_line_is_clean_again() {
        let mut target = strict(5000);
        assert_eq!(measure(&mut target, 0, 60, |index| if index % 5 == 1 { 0 } else { 20 }).len(), 1);
        let news = measure(&mut target, 300, 60, |_| 20);
        // Còn 5 gói mất trong 60 lần gần nhất thì là 8,3%.
        assert_eq!(news, [News::Ended { topic: Topic::Loss, last: 455_000 }]);
    }

    #[test]
    fn loss_ignores_outages() {
        let mut target = strict(5000);
        let ping = Topic::Ping;
        let news = measure(&mut target, 0, 200, |index| if (40..70).contains(&index) { 0 } else { 20 });
        assert_eq!(news, [began(ping, 200, ""), News::Ended { topic: ping, last: 350_000 }]);
        // Đang mất gói mà mất hẳn thì sự việc nhỏ nhường chỗ cho sự việc lớn.
        let news = measure(&mut target, 1000, 63, |index| if index % 5 == 1 || index >= 60 { 0 } else { 20 });
        let lost = News::Lost { topic: Topic::Loss, last: 1_300_000 };
        assert_eq!(news[1..], [lost, began(ping, 1300, "")], "{news:?}");
        let news = measure(&mut target, 1315, 15, |_| 20);
        assert_eq!(news, [News::Ended { topic: ping, last: 1_315_000 }], "có lại thì không tính những gói mất trước đó");
    }

    #[test]
    fn starting_without_network_is_not_loss() {
        let news = measure(&mut strict(1000), 0, 60, |index| if index < 5 { 0 } else { 20 });
        assert_eq!(news, []);
        let mut target = Watch::new(1000, false);
        target.set_rules(&Rules { loss: Limit { on: true, value: 10 }, ..Rules::default() });
        assert_eq!(measure(&mut target, 0, 90, |_| 0), [], "đích chưa trả lời bao giờ");
    }

    #[test]
    fn slow_pace_looks_further_back() {
        let mut target = strict(60_000);
        let news: Vec<_> = (0..40).flat_map(|index| measure(&mut target, index * 60, 1, |_| 300)).collect();
        assert_eq!(news, [began(Topic::Slow, 9 * 60, "300,0 ms, quá mức 100 ms")], "đủ 10 lần đo thì xét được");
        let news: Vec<_> =
            (40..80).flat_map(|index| measure(&mut target, index * 60, 1, |_| if index % 3 == 0 { 0 } else { 300 })).collect();
        assert_eq!(news.len(), 1, "{news:?}");
    }

    #[test]
    fn switching_a_rule_off_ends_its_event() {
        let mut target = strict(5000);
        assert_eq!(measure(&mut target, 0, 20, |_| 300).len(), 1);
        let higher = Rules { slow: Limit { on: true, value: 500 }, ..Rules::default() };
        assert_eq!(target.set_rules(&higher), [], "đổi mức thì để lần đo sau quyết định");
        assert_eq!(measure(&mut target, 100, 1, |_| 300), [News::Ended { topic: Topic::Slow, last: 100_000 }]);
        target.set_rules(&Rules { slow: Limit { on: true, value: 200 }, ..Rules::default() });
        assert_eq!(measure(&mut target, 105, 1, |_| 300).len(), 1);
        assert_eq!(target.set_rules(&Rules::default()), [News::Lost { topic: Topic::Slow, last: 105_000 }]);
        assert_eq!(measure(&mut target, 110, 50, |_| 300), []);
        assert_eq!(target.stop(), []);
    }

    #[test]
    fn sleeping_clears_old_readings() {
        let mut target = strict(5000);
        assert_eq!(measure(&mut target, 0, 20, |_| 300).len(), 1);
        assert_eq!(measure(&mut target, 5000, 9, |_| 300), [News::Lost { topic: Topic::Slow, last: 95_000 }]);
        assert_eq!(measure(&mut target, 5045, 1, |_| 300).len(), 1, "đủ 10 lần đo mới");
    }

    const OPEN: Outcome = Outcome::Open { rtt_us: 900 };

    /// Thử mỗi 10 giây, bắt đầu từ giây thứ `start`: `o` là được, `x` là bị từ chối, `.` là im lặng.
    fn port(watch: &mut PortWatch, start: Millis, text: &str) -> Vec<News> {
        let outcome = |symbol| match symbol {
            'o' => OPEN,
            'x' => Outcome::Refused,
            _ => Outcome::Silent,
        };
        text.chars().zip(0..).flat_map(|(symbol, index)| watch.observe((start + index * 10) * 1000, &outcome(symbol))).collect()
    }

    fn started(port: Port, second: Millis, detail: &str) -> News {
        News::Started { topic: Topic::Port(port), first: second * 1000, detail: detail.into() }
    }
    fn ended(port: Port, second: Millis) -> News {
        News::Ended { topic: Topic::Port(port), last: second * 1000 }
    }

    #[test]
    fn refused_tcp_port_alarms_after_three_tries() {
        let web = Port::Tcp(443);
        let seen = port(&mut PortWatch::new(web, false), 0, "oxxoxxxxo..o...o");
        let (refused, silent) = (started(web, 40, "bị từ chối"), started(web, 120, "không trả lời"));
        assert_eq!(seen, [refused, ended(web, 80), silent, ended(web, 150)]);
        let never = port(&mut PortWatch::new(web, false), 0, "xxxxx");
        assert_eq!(never, [started(web, 0, "bị từ chối")], "chưa được lần nào cũng báo, sau 30 giây");
        assert_eq!(port(&mut PortWatch::new(web, false), 0, "....."), [started(web, 0, "không trả lời")]);
    }

    #[test]
    fn unreachable_port_says_why() {
        let web = Port::Tcp(443);
        let mut watch = PortWatch::new(web, false);
        let failed = Outcome::Failed("máy này không có đường ra mạng".into());
        let seen: Vec<_> =
            [OPEN, failed.clone(), failed.clone(), failed].iter().zip(0..).flat_map(|(o, at)| watch.observe(at, o)).collect();
        assert_eq!(
            seen,
            [News::Started {
                topic: Topic::Port(web), first: 1, detail: "không thử được: máy này không có đường ra mạng".into()
            }]
        );
    }

    #[test]
    fn quiet_udp_port_never_alarms() {
        let game = Port::Udp(27015);
        let mut watch = PortWatch::new(game, false);
        assert_eq!(port(&mut watch, 0, "...................."), []);
        assert!(!watch.is_suspect() && !watch.answers());
        assert_eq!(port(&mut watch, 200, "xxx..x..."), [started(game, 200, "bị từ chối"), ended(game, 260)], "thôi bị từ chối 3 lần liền");
    }

    #[test]
    fn udp_port_that_stops_answering_alarms() {
        let dns = Port::Udp(53);
        let mut watch = PortWatch::new(dns, false);
        assert_eq!(port(&mut watch, 0, "..o....o"), [started(dns, 30, "không trả lời"), ended(dns, 70)]);
        assert!(watch.answers());
        assert_eq!(port(&mut PortWatch::new(dns, true), 0, "....."), [started(dns, 0, "không trả lời")], "mở lại chương trình vẫn nhớ");
    }

    #[test]
    fn suspicion_ends_with_certainty() {
        let mut watch = PortWatch::new(Port::Tcp(22), false);
        let mut suspect = |start, text: &str| (port(&mut watch, start, text), watch.is_suspect()).1;
        assert_eq!(
            [suspect(0, "o"), suspect(10, "x"), suspect(20, "x"), suspect(30, "x"), suspect(40, "x")],
            [false, true, true, false, false]
        );
        assert_eq!([suspect(50, "o"), suspect(60, "x"), suspect(70, "o")], [false, true, false]);
    }

    #[test]
    fn port_checks_after_sleep_start_over() {
        let web = Port::Tcp(443);
        let mut watch = PortWatch::new(web, false);
        assert_eq!(port(&mut watch, 0, "oxxxx").len(), 1);
        assert_eq!(port(&mut watch, 4000, "xx"), [News::Lost { topic: Topic::Port(web), last: 40_000 }], "mới ngủ dậy thì chưa vội báo");
        assert_eq!(watch.stop(), []);
    }
}
