//! Những sự việc còn phải kể cho một nơi nhận, và lúc nào thì gửi. Ở đây chỉ có quy tắc, không đụng tới mạng hay đĩa.

use crate::alert::{EventRow, Topic};
use crate::format::{DAY, MINUTE};
use crate::model::Millis;
use crate::net::port::REFUSED;
use std::collections::HashMap;
use std::time::{Duration, Instant};

/// Đợi bao lâu trước khi gửi, và gửi thưa tới mức nào.
#[derive(Clone, Copy, Debug)]
pub struct Tempo {
    /// Đợi thêm sau sự việc đầu tiên, để nhiều đích hỏng cùng lúc chỉ thành một tin.
    pub hold: Duration,
    /// Khoảng cách ngắn nhất và dài nhất giữa hai tin. Chập chờn liên tục thì khoảng cách tăng gấp đôi sau mỗi tin.
    pub gap: [Duration; 2],
    /// Yên ắng chừng này rồi thì khoảng cách trở về ngắn nhất.
    pub quiet: Duration,
    /// Đích vừa có lại thì đợi thêm rồi mới nói tới cổng của nó, vì cổng thường có lại ngay sau đó.
    pub grace: Duration,
    /// Gửi không được thì thử lại sau chừng này, rồi thưa dần tới mức sau.
    pub retry: [Duration; 2],
}

impl Tempo {
    /// Zalo tính hạn mức tin mỗi tháng, nên tin phải thưa.
    pub const CHAT: Self = Self {
        hold: Duration::from_secs(4),
        gap: [Duration::from_secs(30), Duration::from_secs(15 * 60)],
        quiet: Duration::from_secs(30 * 60),
        grace: Duration::from_secs(30),
        retry: [Duration::from_secs(10), Duration::from_secs(60)],
    };
    pub const DESKTOP: Self = Self { gap: [Duration::from_secs(10), Duration::from_secs(5 * 60)], ..Self::CHAT };

    /// Nhanh gấp `times` lần, để kiểm thử không phải đợi.
    pub fn faster(self, times: u32) -> Self {
        let Self { hold, gap, quiet, grace, retry } = self;
        let shorten = |pair: [Duration; 2]| pair.map(|time| time / times);
        Self { hold: hold / times, gap: shorten(gap), quiet: quiet / times, grace: grace / times, retry: shorten(retry) }
    }
}

/// Một sự việc, cùng những gì người nhận đã biết về nó.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Post {
    pub event: EventRow,
    /// Người nhận đã được báo là việc này bắt đầu.
    pub is_known: bool,
    /// Ngừng theo dõi lúc việc chưa hết (`event.cut`), rồi theo dõi lại thì thấy đã bình thường vào lúc này.
    pub fine: Option<Millis>,
}

impl Post {
    pub fn is_over(&self) -> bool {
        self.fine.is_some() || self.event.last.is_some() && !self.event.cut
    }

    /// Người nhận đang tưởng là còn hỏng, mà chương trình thì chưa biết nay ra sao.
    fn is_unsettled(&self) -> bool {
        self.event.cut && self.fine.is_none()
    }

    fn is_about(&self, target: i64, topic: Topic) -> bool {
        self.event.target == target && self.event.topic == topic
    }
}

struct Entry {
    post: Post,
    /// Có điều chưa kể từ lúc này. `None` là không có gì mới, hoặc việc cả đích mất kết nối đã nói thay.
    since: Option<Instant>,
    /// Cổng này im lặng vì cả đích mất kết nối.
    is_covered: bool,
}

/// Quá lâu rồi thì thôi không kể nữa.
const STALE: Millis = DAY;

pub struct Queue {
    tempo: Tempo,
    entries: Vec<Entry>,
    /// Lần gửi được gần nhất, và khoảng cách phải giữ kể từ đó.
    sent: Option<Instant>,
    gap: Duration,
    /// Lần cuối nhắc tới mỗi đích.
    mentioned: HashMap<i64, Instant>,
    /// Số lần gửi hỏng liền nhau, và lúc được thử lại.
    failures: u32,
    retry: Option<Instant>,
    /// Gửi nữa cũng vô ích, cho tới khi người dùng sửa.
    is_stuck: bool,
    /// Tin đang trên đường, đánh số để không nhầm với tin trước.
    flying: Option<(u64, Vec<Post>)>,
    flights: u64,
    is_changed: bool,
}

impl Queue {
    /// `posts` là những gì còn dở từ lần chạy trước, `clock` là giờ trên đồng hồ.
    pub fn new(tempo: Tempo, posts: Vec<Post>, now: Instant, clock: Millis) -> Self {
        let mut queue = Self {
            tempo,
            entries: Vec::new(),
            sent: None,
            gap: tempo.gap[0],
            mentioned: HashMap::new(),
            failures: 0,
            retry: None,
            is_stuck: false,
            flying: None,
            flights: 0,
            is_changed: false,
        };
        let entry = |post: Post| Entry { since: (!post.is_known || post.is_over()).then_some(now), is_covered: false, post };
        queue.entries.extend(posts.into_iter().map(entry));
        queue.drop_old(clock);
        queue
    }

    /// Một sự việc vừa bắt đầu, vừa hết, hoặc vừa phải bỏ dở.
    pub fn note(&mut self, event: &EventRow, now: Instant) {
        self.is_changed = true;
        // Không gửi được nhiều ngày liền thì hàng đợi vẫn không dài mãi.
        self.drop_old(event.last.unwrap_or(event.first));
        if let Some(index) = self.entries.iter().position(|entry| entry.post.event.id == event.id) {
            let entry = &mut self.entries[index];
            entry.post.event = event.clone();
            let is_outdone = event.cut && !entry.post.is_known && matches!(event.topic, Topic::Slow | Topic::Loss);
            if entry.is_covered && event.last.is_some() || is_outdone {
                // Hỏng cùng đích rồi có lại cùng đích, thì tin về đích đã đủ. Chậm mà chưa kịp kể đã mất hẳn thì cũng vậy.
                self.entries.remove(index);
            } else if entry.post.is_over() {
                entry.since.get_or_insert(now);
            }
        } else {
            // Lại hỏng: tin mới thay cho việc còn đợi xem nay ra sao.
            self.entries.retain(|Entry { post, .. }| !(post.is_known && post.is_unsettled() && post.is_about(event.target, event.topic)));
            let post = Post { event: event.clone(), is_known: false, fine: None };
            self.entries.push(Entry { post, since: Some(now), is_covered: false });
        }
        self.cover_ports(event.target, now);
    }

    /// Cả đích mất kết nối thì các cổng của nó im lặng là lẽ đương nhiên. Cổng từ chối thì vẫn kể, vì như thế là máy còn sống.
    fn cover_ports(&mut self, target: i64, now: Instant) {
        let is_outage = |entry: &&Entry| entry.post.is_about(target, Topic::Ping) && entry.post.event.last.is_none();
        let outage = self.entries.iter().find(is_outage).map(|entry| entry.post.event.first);
        for entry in self.entries.iter_mut().filter(|entry| entry.post.event.target == target && !entry.post.is_known) {
            let event = &entry.post.event;
            let is_silent_port = matches!(event.topic, Topic::Port(_)) && event.last.is_none() && event.detail != REFUSED;
            match outage {
                Some(first) if is_silent_port && event.first >= first - MINUTE => (entry.since, entry.is_covered) = (None, true),
                None if entry.is_covered && entry.since.is_none() => entry.since = Some(now + self.tempo.grace - self.tempo.hold),
                _ => {}
            }
        }
    }

    /// Những sự việc phải bỏ dở, cần xem nay ra sao.
    pub fn unsettled(&self, target: i64) -> impl Iterator<Item = Topic> {
        let posts = self.entries.iter().map(|entry| &entry.post);
        posts.filter(move |post| post.event.target == target && post.is_unsettled()).map(|post| post.event.topic)
    }

    /// Theo dõi lại thì thấy điều này đã bình thường, vào lúc `at`.
    pub fn settle(&mut self, target: i64, topic: Topic, at: Millis, now: Instant) {
        for entry in self.entries.iter_mut().filter(|entry| entry.post.is_unsettled() && entry.post.is_about(target, topic)) {
            entry.post.fine = Some(at);
            entry.since.get_or_insert(now);
            self.is_changed = true;
        }
    }

    /// Thôi kể về một đích, hoặc chỉ một chuyện của đích đó.
    pub fn forget(&mut self, target: i64, topic: Option<Topic>, now: Instant) {
        let is_unwanted = |post: &Post| post.event.target == target && topic.is_none_or(|topic| post.event.topic == topic);
        let before = self.entries.len();
        self.entries.retain(|entry| !is_unwanted(&entry.post));
        self.is_changed |= self.entries.len() < before;
        self.cover_ports(target, now);
    }

    /// Bỏ hết, khi người dùng tắt nơi nhận này.
    pub fn clear(&mut self) {
        self.entries.clear();
        (self.flying, self.retry, self.failures, self.is_stuck, self.is_changed) = (None, None, 0, false, true);
    }

    /// Lúc sớm nhất cần gửi. `None` là không có gì để gửi, hoặc đang đợi kết quả của tin trước.
    pub fn due(&self) -> Option<Instant> {
        if self.is_stuck || self.flying.is_some() {
            return None;
        }
        let ready = |entry: &Entry| {
            let since = entry.since?;
            // Đích nào yên ắng lâu nay thì không phải đợi vì một đích khác đang chập chờn.
            let is_noisy = self.mentioned.get(&entry.post.event.target).is_some_and(|last| since < *last + self.tempo.quiet);
            let gap = if is_noisy { self.gap } else { self.tempo.gap[0] };
            Some((since + self.tempo.hold).max(self.sent.map_or(since, |sent| sent + gap)))
        };
        let first = self.entries.iter().filter_map(ready).min()?;
        Some(self.retry.map_or(first, |retry| first.max(retry)))
    }

    /// Mọi điều chưa kể, nếu đã tới lúc gửi, kèm số của tin. `clock` là giờ trên đồng hồ.
    pub fn take(&mut self, now: Instant, clock: Millis) -> Option<(u64, Vec<Post>)> {
        if self.due()? > now {
            return None;
        }
        self.drop_old(clock);
        let mut posts = Vec::new();
        for entry in self.entries.iter_mut().filter(|entry| entry.since.is_some_and(|since| since <= now)) {
            entry.is_covered = false;
            posts.push(entry.post.clone());
        }
        if posts.is_empty() {
            return None;
        }
        self.flights += 1;
        self.flying = Some((self.flights, posts.clone()));
        Some((self.flights, posts))
    }

    fn drop_old(&mut self, clock: Millis) {
        let before = self.entries.len();
        let latest = |post: &Post| post.fine.or(post.event.last);
        self.entries.retain(|entry| latest(&entry.post).is_none_or(|at| clock - at <= STALE));
        self.is_changed |= self.entries.len() < before;
    }

    /// Tin số `flight` đã tới nơi. Trả về `false` nếu đó không phải tin đang đợi.
    pub fn delivered(&mut self, flight: u64, now: Instant) -> bool {
        let Some((_, posts)) = self.flying.take_if(|(number, _)| *number == flight) else { return false };
        for told in &posts {
            self.mentioned.insert(told.event.target, now);
            if told.is_over() {
                self.entries.retain(|entry| entry.post.event.id != told.event.id);
            } else if let Some(entry) = self.entries.iter_mut().find(|entry| entry.post.event.id == told.event.id) {
                entry.post.is_known = true;
                // Có thể đã hết trong lúc tin đang trên đường.
                entry.since = entry.post.is_over().then_some(now);
            }
        }
        let is_calm = self.sent.is_none_or(|sent| now - sent >= self.tempo.quiet);
        let [least, most] = self.tempo.gap;
        self.gap = if is_calm { least } else { (self.gap * 2).min(most) };
        (self.sent, self.retry, self.failures, self.is_stuck, self.is_changed) = (Some(now), None, 0, false, true);
        true
    }

    /// Tin số `flight` chưa tới nơi, sẽ gửi lại. `after` là thời gian máy chủ bắt đợi.
    pub fn failed(&mut self, flight: u64, now: Instant, after: Option<Duration>) -> bool {
        let is_mine = self.flying.take_if(|(number, _)| *number == flight).is_some();
        if is_mine {
            let [first, last] = self.tempo.retry;
            self.retry = Some(now + after.unwrap_or_else(|| (first * (1 << self.failures.min(8))).min(last)));
            self.failures += 1;
        }
        is_mine
    }

    /// Tin số `flight` chưa tới nơi, và gửi lại cũng thế cho tới khi có [`Self::resume`].
    pub fn stick(&mut self, flight: u64) -> bool {
        let is_mine = self.flying.take_if(|(number, _)| *number == flight).is_some();
        self.is_stuck |= is_mine;
        is_mine
    }

    /// Người dùng đã sửa, hoặc vừa gửi thử được: gửi tiếp ngay.
    pub fn resume(&mut self) {
        (self.is_stuck, self.retry, self.failures) = (false, None, 0);
    }

    /// Số sự việc còn phải kể.
    pub fn waiting(&self) -> usize {
        self.entries.iter().filter(|entry| entry.since.is_some()).count()
    }

    /// Những gì cần giữ cho lần chạy sau, nếu có thay đổi từ lần hỏi trước.
    pub fn changes(&mut self) -> Option<Vec<Post>> {
        let is_worth_keeping = |entry: &&Entry| !entry.is_covered;
        std::mem::take(&mut self.is_changed).then(|| self.entries.iter().filter(is_worth_keeping).map(|entry| entry.post.clone()).collect())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::model::Port;

    const WEB: Topic = Topic::Port(Port::Tcp(443));

    /// Hàng đợi chạy theo đồng hồ giả, tính bằng giây.
    struct Desk {
        queue: Queue,
        start: Instant,
        /// Các tin đã gửi: lúc nào, gồm những gì.
        sent: Vec<(i64, String)>,
        /// Mạng hỏng tới lúc này.
        offline: i64,
    }

    impl Desk {
        fn new() -> Self {
            let start = Instant::now();
            Self { queue: Queue::new(Tempo::CHAT, Vec::new(), start, 0), start, sent: Vec::new(), offline: 0 }
        }

        fn at(&self, second: i64) -> Instant {
            self.start + Duration::from_secs(second as u64)
        }

        fn note(&mut self, second: i64, event: &EventRow) {
            self.queue.note(event, self.at(second));
        }

        /// Cho đồng hồ chạy từng giây.
        fn run(&mut self, seconds: std::ops::RangeInclusive<i64>) {
            for second in seconds {
                let now = self.at(second);
                let Some((flight, posts)) = self.queue.take(now, second * 1000) else { continue };
                if second < self.offline {
                    assert!(self.queue.failed(flight, now, None));
                } else {
                    self.sent.push((second, posts.iter().map(tell).collect::<Vec<_>>().join(" ")));
                    assert!(self.queue.delivered(flight, now));
                }
            }
        }

        fn sent(&self) -> Vec<(i64, &str)> {
            self.sent.iter().map(|(second, text)| (*second, text.as_str())).collect()
        }
    }

    /// `1x` là việc số 1 bắt đầu, `1o` là đã hết, `1xo` là cả hai, `1?` là phải bỏ dở, `1+` là xem lại thì thấy đã ổn.
    fn tell(post: &Post) -> String {
        let end = match (post.is_over(), post.event.cut) {
            (true, true) => "+",
            (true, false) => "o",
            (false, true) => "?",
            (false, false) => "",
        };
        format!("{}{}{end}", post.event.id, if post.is_known { "" } else { "x" })
    }

    /// Sự việc số `id` của một đích, tính bằng giây.
    fn event(id: i64, target: i64, topic: Topic, first: i64, last: Option<i64>) -> EventRow {
        let last = last.map(|last| last * 1000);
        EventRow { id, target, topic, first: first * 1000, last, cut: false, detail: "không trả lời".into() }
    }

    fn cut(event: EventRow) -> EventRow {
        EventRow { cut: true, ..event }
    }

    #[test]
    fn first_news_waits_for_company() {
        let mut desk = Desk::new();
        desk.note(10, &event(1, 1, Topic::Ping, 3, None));
        desk.note(12, &event(2, 2, Topic::Ping, 4, None));
        desk.run(10..=60);
        assert_eq!(desk.sent(), [(14, "1x 2x")]);
        assert_eq!(desk.queue.waiting(), 0);
        desk.note(100, &event(1, 1, Topic::Ping, 3, Some(100)));
        desk.run(100..=200);
        assert_eq!(desk.sent()[1..], [(104, "1o")]);
    }

    #[test]
    fn outage_over_before_sending_is_one_message() {
        let mut desk = Desk::new();
        desk.note(10, &event(1, 1, Topic::Ping, 3, None));
        desk.note(12, &event(1, 1, Topic::Ping, 3, Some(12)));
        desk.note(12, &event(2, 1, Topic::Route, 12, Some(12)));
        desk.run(10..=9000);
        assert_eq!(desk.sent(), [(14, "1xo 2xo")], "nói một lần rồi thôi");
        assert_eq!(desk.queue.entries.len(), 0);
    }

    #[test]
    fn flapping_all_day_is_bounded() {
        let mut desk = Desk::new();
        let (mut last, day) = (0, 24 * 3600);
        for (index, second) in (0..day).step_by(40).enumerate() {
            let id = index as i64 + 1;
            desk.note(second, &event(id, 1, Topic::Ping, second, None));
            desk.run(second..=second + 19);
            desk.note(second + 20, &event(id, 1, Topic::Ping, second, Some(second + 20)));
            desk.run(second + 20..=second + 39);
            last = id;
        }
        let times: Vec<i64> = desk.sent.iter().map(|(second, _)| *second).collect();
        let gaps: Vec<i64> = times.windows(2).map(|pair| pair[1] - pair[0]).collect();
        assert_eq!(gaps[..6], [30, 60, 120, 240, 480, 900]);
        assert!(gaps[6..].iter().all(|gap| *gap == 900) && times.len() < 110, "{} tin một ngày", times.len());
        desk.run(day..=day + 900);
        assert!(desk.sent.last().unwrap().1.ends_with(&format!("{last}xo")), "việc cuối cùng cũng được kể");
        desk.note(day + 3000, &event(last + 1, 1, Topic::Ping, day, None));
        desk.run(day + 3000..=day + 3100);
        assert_eq!(desk.sent.last().unwrap().0, day + 3004, "yên nửa giờ rồi thì lại báo ngay");
        desk.note(day + 3101, &event(last + 1, 1, Topic::Ping, day, Some(day + 3101)));
        desk.run(day + 3101..=day + 3200);
        assert_eq!(desk.sent.last().unwrap().0, day + 3105, "và khoảng cách trở về ngắn nhất");
    }

    #[test]
    fn calm_target_is_not_held_by_a_flapping_one() {
        let mut desk = Desk::new();
        for (index, second) in (0..4000).step_by(20).enumerate() {
            desk.note(second, &event(index as i64 + 1, 1, Topic::Route, second, Some(second)));
            if second == 3000 {
                desk.note(3000, &event(9999, 2, Topic::Ping, 2990, None));
            }
            desk.run(second..=second + 19);
        }
        let told = desk.sent.iter().find(|(_, text)| text.contains("9999x")).unwrap().0;
        assert!((3004..=3034).contains(&told), "đích đang yên mà hỏng thì báo ngay, không đợi tới {told}");
    }

    #[test]
    fn stuck_bot_does_not_pile_up_news_forever() {
        let mut desk = Desk::new();
        desk.note(0, &event(1, 1, Topic::Ping, 0, None));
        let (flight, _) = desk.queue.take(desk.at(4), 4000).unwrap();
        assert!(desk.queue.stick(flight));
        for hour in 1..=100 {
            desk.note(hour * 3600, &event(hour + 1, 2, Topic::Route, hour * 3600, Some(hour * 3600)));
        }
        assert_eq!(desk.queue.waiting(), 1 + 25, "việc chưa hết, và các việc trong 24 giờ gần nhất");
    }

    #[test]
    fn network_loss_is_retried() {
        let mut desk = Desk::new();
        desk.offline = 500;
        desk.note(0, &event(1, 1, Topic::Ping, 0, None));
        desk.run(0..=300);
        assert_eq!(
            (desk.sent().len(), desk.queue.waiting(), desk.queue.failures),
            (0, 1, 7),
            "gửi vào giây 4, 14, 34, 74 rồi mỗi phút một lần"
        );
        desk.note(400, &event(1, 1, Topic::Ping, 0, Some(400)));
        desk.run(301..=900);
        assert_eq!(desk.sent(), [(554, "1xo")]);
    }

    #[test]
    fn server_may_ask_for_a_longer_wait() {
        let mut desk = Desk::new();
        desk.note(0, &event(1, 1, Topic::Ping, 0, None));
        let (flight, _) = desk.queue.take(desk.at(4), 4000).unwrap();
        desk.queue.failed(flight, desk.at(4), Some(Duration::from_secs(3600)));
        desk.run(5..=4000);
        assert_eq!(desk.sent(), [(3604, "1x")]);
    }

    #[test]
    fn stuck_waits_for_the_user() {
        let mut desk = Desk::new();
        desk.note(0, &event(1, 1, Topic::Ping, 0, None));
        let (flight, _) = desk.queue.take(desk.at(4), 4000).unwrap();
        assert!(desk.queue.stick(flight));
        desk.run(5..=4000);
        assert_eq!((desk.sent().len(), desk.queue.waiting()), (0, 1));
        desk.queue.resume();
        desk.run(4001..=4002);
        assert_eq!(desk.sent(), [(4001, "1x")]);
    }

    #[test]
    fn news_while_sending_is_kept() {
        let mut desk = Desk::new();
        desk.note(0, &event(1, 1, Topic::Ping, 0, None));
        let (flight, posts) = desk.queue.take(desk.at(4), 4000).unwrap();
        assert_eq!(tell(&posts[0]), "1x");
        assert_eq!(desk.queue.due(), None, "mỗi lúc chỉ một tin trên đường");
        desk.note(5, &event(1, 1, Topic::Ping, 0, Some(5)));
        assert!(!desk.queue.delivered(flight + 1, desk.at(6)), "kết quả của tin khác thì bỏ qua");
        assert!(desk.queue.delivered(flight, desk.at(6)));
        desk.run(7..=100);
        assert_eq!(desk.sent(), [(36, "1o")]);
    }

    #[test]
    fn ports_of_a_dead_target_go_without_saying() {
        let mut desk = Desk::new();
        desk.note(10, &event(1, 1, Topic::Ping, 3, None));
        desk.note(20, &event(2, 1, WEB, 5, None));
        desk.note(21, &event(3, 2, WEB, 6, None));
        desk.run(10..=99);
        assert_eq!(desk.sent(), [(14, "1x"), (44, "3x")], "cổng của đích khác thì vẫn kể");
        assert_eq!(desk.queue.changes().unwrap().len(), 2, "điều không kể thì cũng không cần nhớ");
        desk.note(100, &event(1, 1, Topic::Ping, 3, Some(100)));
        desk.note(108, &event(2, 1, WEB, 5, Some(108)));
        desk.run(100..=999);
        assert_eq!(desk.sent()[2..], [(104, "1o")]);
    }

    #[test]
    fn port_still_dead_after_its_target_is_back_is_told() {
        let mut desk = Desk::new();
        // Cổng được nhận ra là hỏng trước cả đích.
        desk.note(9, &event(1, 1, WEB, 4, None));
        desk.note(10, &event(2, 1, Topic::Ping, 3, None));
        desk.run(9..=99);
        assert_eq!(desk.sent(), [(14, "2x")]);
        desk.note(100, &event(2, 1, Topic::Ping, 3, Some(100)));
        desk.run(100..=300);
        assert_eq!(desk.sent()[1..], [(104, "2o"), (164, "1x")], "đợi cổng nửa phút, và cách tin trước một phút");
        desk.note(301, &event(1, 1, WEB, 4, Some(301)));
        desk.run(301..=400);
        assert_eq!(desk.sent()[3..], [(305, "1o")], "đã kể lúc hỏng thì phải kể lúc hết");
    }

    #[test]
    fn port_trouble_of_its_own_is_told() {
        let mut desk = Desk::new();
        desk.note(0, &event(1, 1, WEB, 0, None));
        desk.run(0..=599);
        desk.note(600, &event(2, 1, Topic::Ping, 600, None));
        let refused = EventRow { detail: REFUSED.into(), ..event(3, 1, Topic::Port(Port::Tcp(80)), 610, None) };
        desk.note(620, &refused);
        desk.run(600..=800);
        assert_eq!(desk.sent(), [(4, "1x"), (604, "2x"), (664, "3x")], "từ chối kết nối nghĩa là máy còn sống");
        desk.note(801, &event(1, 1, WEB, 0, Some(801)));
        desk.run(801..=1000);
        assert_eq!(desk.sent()[3..], [(805, "1o")], "hỏng từ lâu trước đó thì không phải tại đích");

        let mut desk = Desk::new();
        desk.offline = 700;
        desk.note(0, &event(1, 1, WEB, 0, None));
        desk.note(600, &event(2, 1, Topic::Ping, 600, None));
        desk.run(0..=760);
        assert_eq!(desk.sent()[0].1, "1x 2x", "chưa kịp kể thì cũng thế");
    }

    #[test]
    fn port_told_before_its_target_died_is_closed() {
        let mut desk = Desk::new();
        desk.note(0, &event(1, 1, WEB, 0, None));
        desk.run(0..=19);
        desk.note(20, &event(2, 1, Topic::Ping, 15, None));
        desk.run(20..=99);
        desk.note(100, &event(2, 1, Topic::Ping, 15, Some(100)));
        desk.note(101, &event(1, 1, WEB, 0, Some(101)));
        desk.run(100..=300);
        assert_eq!(desk.sent(), [(4, "1x"), (34, "2x"), (104, "1o 2o")]);
    }

    #[test]
    fn interrupted_outage_is_settled_later() {
        let mut desk = Desk::new();
        desk.note(0, &event(1, 1, Topic::Ping, 0, None));
        desk.run(0..=99);
        desk.note(100, &cut(event(1, 1, Topic::Ping, 0, Some(100))));
        desk.run(100..=199);
        assert_eq!(desk.sent(), [(4, "1x")], "tạm dừng thì chưa có gì để kể");
        assert_eq!(desk.queue.unsettled(1).collect::<Vec<_>>(), [Topic::Ping]);
        assert_eq!(desk.queue.unsettled(2).count(), 0);
        desk.queue.settle(1, Topic::Ping, 200_000, desk.at(200));
        assert_eq!(desk.queue.unsettled(1).count(), 0);
        desk.run(200..=999);
        assert_eq!(desk.sent()[1..], [(204, "1+")]);
        assert_eq!(desk.queue.entries.len(), 0);
    }

    #[test]
    fn new_outage_replaces_the_interrupted_one() {
        let mut desk = Desk::new();
        desk.note(0, &event(1, 1, Topic::Ping, 0, None));
        desk.run(0..=99);
        desk.note(100, &cut(event(1, 1, Topic::Ping, 0, Some(100))));
        desk.note(200, &event(2, 1, Topic::Ping, 200, None));
        desk.run(200..=300);
        assert_eq!(desk.sent()[1..], [(204, "2x")]);
        assert_eq!(desk.queue.unsettled(1).count(), 0);
    }

    #[test]
    fn untold_outages_are_all_kept() {
        let mut desk = Desk::new();
        desk.offline = 300;
        desk.note(0, &event(1, 1, Topic::Ping, 0, None));
        desk.note(100, &cut(event(1, 1, Topic::Ping, 0, Some(100))));
        desk.note(200, &event(2, 1, Topic::Ping, 200, None));
        desk.run(0..=400);
        assert_eq!(desk.sent()[0].1, "1x? 2x");
    }

    #[test]
    fn slowness_cut_short_by_an_outage_is_not_told() {
        let mut desk = Desk::new();
        desk.note(0, &event(1, 1, Topic::Slow, 0, None));
        desk.note(2, &cut(event(1, 1, Topic::Slow, 0, Some(2))));
        desk.note(2, &event(2, 1, Topic::Ping, 1, None));
        desk.run(0..=99);
        assert_eq!(desk.sent(), [(6, "2x")]);

        let mut desk = Desk::new();
        desk.note(0, &event(1, 1, Topic::Slow, 0, None));
        desk.run(0..=99);
        desk.note(100, &cut(event(1, 1, Topic::Slow, 0, Some(100))));
        assert_eq!(desk.queue.unsettled(1).collect::<Vec<_>>(), [Topic::Slow], "đã kể rồi thì phải xem lại sau");
    }

    #[test]
    fn unfinished_business_survives_a_restart() {
        let mut desk = Desk::new();
        desk.note(0, &event(1, 1, Topic::Ping, 0, None));
        desk.note(0, &event(4, 3, Topic::Ping, 0, None));
        desk.run(0..=9);
        desk.note(10, &event(2, 2, Topic::Ping, 10, None));
        desk.note(10, &event(4, 3, Topic::Ping, 0, Some(10)));
        assert!(desk.queue.changes().is_some());
        assert_eq!(desk.queue.changes(), None, "không đổi gì thì khỏi ghi lại");
        desk.note(11, &event(3, 1, Topic::Route, 11, Some(11)));
        // Mở lại chương trình thì các việc dang dở đã được cắt ở lần đo cuối.
        let mut kept = desk.queue.changes().unwrap();
        kept.iter_mut()
            .filter(|post| post.event.last.is_none())
            .for_each(|post| post.event = cut(EventRow { last: Some(12_000), ..post.event.clone() }));
        let opened = |clock: i64| {
            let mut desk = Desk::new();
            desk.queue = Queue::new(Tempo::CHAT, kept.clone(), desk.start, clock * 1000);
            desk.run(0..=99);
            desk.sent.into_iter().map(|(_, text)| text).collect::<Vec<_>>()
        };
        assert_eq!(opened(1000), ["4o 2x? 3xo"]);
        assert!(opened(2 * 24 * 3600).is_empty(), "để quá một ngày thì thôi");
    }

    #[test]
    fn old_news_is_dropped() {
        let mut desk = Desk::new();
        let day = 24 * 3600;
        desk.offline = 2 * day;
        desk.note(0, &event(1, 1, Topic::Route, 0, Some(0)));
        desk.note(0, &event(2, 1, Topic::Ping, 0, None));
        desk.note(day + 100, &event(3, 1, Topic::Route, day + 100, Some(day + 100)));
        desk.run(2 * day - 200..=2 * day + 100);
        assert_eq!(desk.sent.len(), 1);
        assert_eq!(desk.sent[0].1, "2x 3xo", "việc chưa hết thì dù bắt đầu lâu rồi vẫn phải kể");
    }

    #[test]
    fn unwanted_news_is_forgotten() {
        let mut desk = Desk::new();
        desk.note(0, &event(1, 1, Topic::Ping, 0, None));
        desk.note(0, &event(2, 1, WEB, 0, None));
        desk.note(0, &event(3, 2, Topic::Ping, 0, None));
        desk.queue.forget(1, Some(Topic::Ping), desk.at(1));
        desk.run(0..=40);
        assert_eq!(desk.sent(), [(4, "3x"), (34, "2x")], "thôi báo mất kết nối thì cổng không còn được nói thay");
        desk.note(50, &event(4, 2, Topic::Route, 50, Some(50)));
        desk.queue.forget(2, None, desk.at(51));
        assert_eq!(desk.queue.waiting(), 0);
        desk.note(60, &event(5, 1, Topic::Route, 60, Some(60)));
        desk.queue.clear();
        assert_eq!((desk.queue.waiting(), desk.queue.changes()), (0, Some(vec![])));
    }
}
