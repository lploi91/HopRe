//! Các sự việc: đích mất kết nối, cổng hỏng, đường chậm, đổi đường. Phần nhận ra chúng nằm trong [`watch`].

use crate::format;
use crate::lang::{Lang, lang};
use crate::model::{Millis, Port};
use crate::net::port;
use crate::{tr, trf};
use std::collections::VecDeque;

pub mod watch;

/// Chuyện gì xảy ra.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Topic {
    /// Đích không trả lời ping.
    Ping,
    Port(Port),
    /// Độ trễ quá mức đã đặt.
    Slow,
    /// Mất gói quá mức đã đặt.
    Loss,
    Route,
}

impl Topic {
    /// Dạng ghi trong cơ sở dữ liệu.
    pub fn code(self) -> String {
        match self {
            Self::Ping => "ping".into(),
            Self::Port(port) => port.code(),
            Self::Slow => "slow".into(),
            Self::Loss => "loss".into(),
            Self::Route => "route".into(),
        }
    }

    pub fn parse(code: &str) -> Option<Self> {
        match code {
            "ping" => Some(Self::Ping),
            "slow" => Some(Self::Slow),
            "loss" => Some(Self::Loss),
            "route" => Some(Self::Route),
            other => Port::parse(other).map(Self::Port),
        }
    }
}

/// Những điều cần báo về một đích. Mất kết nối và đổi đường thì lúc nào cũng được ghi vào nhật ký.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Rules {
    pub down: bool,
    pub route: bool,
    /// Độ trễ trung bình của một phút, tính bằng ms.
    pub slow: Limit,
    /// Phần trăm gói mất trong 5 phút.
    pub loss: Limit,
}

/// Mức không nên vượt. Đang tắt thì mức cũ vẫn được nhớ.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Limit {
    pub on: bool,
    pub value: u32,
}

impl Default for Rules {
    fn default() -> Self {
        Self { down: true, route: true, slow: Limit { on: false, value: 150 }, loss: Limit { on: false, value: 10 } }
    }
}

impl Rules {
    pub fn wants(&self, topic: Topic) -> bool {
        match topic {
            Topic::Ping => self.down,
            Topic::Route => self.route,
            Topic::Slow => self.slow.on,
            Topic::Loss => self.loss.on,
            // Đã thêm cổng vào danh sách là muốn được báo.
            Topic::Port(_) => true,
        }
    }
}

/// Một sự việc đã ghi lại.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct EventRow {
    pub id: i64,
    pub target: i64,
    pub topic: Topic,
    pub first: Millis,
    /// `None` là chưa hết. Đổi đường thì xong ngay lúc xảy ra.
    pub last: Option<Millis>,
    /// Ngừng theo dõi lúc chưa hết, nên thật ra còn kéo dài hơn.
    pub cut: bool,
    /// Nói thêm bằng lời, luôn cất bằng tiếng Việt; với đổi đường là mã của đường mới.
    pub detail: String,
}

/// Phần nói thêm của một sự việc, bằng tiếng đang dùng. Nhờ vậy những gì đã ghi từ trước cũng đổi tiếng theo.
fn translated(detail: &str) -> String {
    match detail.split_once(OVER) {
        Some((value, limit)) if lang() == Lang::En => format!("{}, over the {limit} limit", value.replace(',', ".")),
        _ => port::translated(detail),
    }
}

/// Đứng giữa số đo được và mức đã đặt.
const OVER: &str = ", quá mức ";

impl EventRow {
    /// Chuyện gì đã xảy ra, chưa viết hoa. Với đổi đường, `change` nói đường mới khác đường cũ ở đâu.
    pub fn words(&self, change: Option<&str>) -> String {
        match self.topic {
            Topic::Ping => tr!("mất kết nối", "connection lost").into(),
            Topic::Port(port) => trf!("cổng {port} {}", "port {port} {}", translated(&self.detail)),
            Topic::Slow => trf!("độ trễ trung bình {}", "average latency {}", translated(&self.detail)),
            Topic::Loss => trf!("mất gói {}", "packet loss {}", translated(&self.detail)),
            Topic::Route => change
                .map_or(tr!("đổi đường", "route changed").into(), |change| trf!("đổi đường. {change}", "route changed. {change}")),
        }
    }

    /// Kéo dài bao lâu. `None` nếu là việc xảy ra rồi xong ngay.
    pub fn length(&self, now: Millis) -> Option<String> {
        if self.topic == Topic::Route {
            return None;
        }
        let length = format::exact_duration((self.last.unwrap_or(now) - self.first).max(0));
        Some(match self.last {
            None => trf!("đang xảy ra, đã {length}", "ongoing, {length} so far"),
            Some(_) if self.cut => trf!("ít nhất {length}", "at least {length}"),
            Some(_) => trf!("kéo dài {length}", "lasted {length}"),
        })
    }

    /// Đường mới, nếu đây là một lần đổi đường.
    pub fn route(&self) -> Option<i64> {
        (self.topic == Topic::Route).then(|| self.detail.parse().ok()).flatten()
    }
}

/// Điều cần ghi lại sau một vòng đo.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum News {
    /// Xảy ra rồi xong ngay.
    Happened {
        topic: Topic,
        at: Millis,
        detail: String,
    },
    Started {
        topic: Topic,
        first: Millis,
        detail: String,
    },
    Ended {
        topic: Topic,
        last: Millis,
    },
    /// Ngừng theo dõi lúc này trong khi sự việc còn dang dở. Không biết bao giờ hết, nên không báo là đã hết.
    Lost {
        topic: Topic,
        last: Millis,
    },
}

/// Nhật ký sự việc của mọi đích, cũ trước.
#[derive(Debug, Default)]
pub struct Log {
    events: VecDeque<EventRow>,
    /// Mã của sự việc gần nhất. Mã được đặt ở đây chứ không đợi đĩa, để đĩa hỏng thì vẫn ghi và báo được.
    latest: i64,
}

impl Log {
    pub fn new(events: Vec<EventRow>, latest: i64) -> Self {
        Self { events: events.into(), latest }
    }

    pub fn iter(&self) -> impl DoubleEndedIterator<Item = &EventRow> {
        self.events.iter()
    }

    /// Trả về sự việc vừa thêm hoặc vừa sửa.
    pub fn note(&mut self, target: i64, news: News) -> Option<&EventRow> {
        let (topic, first, last, detail) = match news {
            News::Happened { topic, at, detail } => (topic, at, Some(at), detail),
            News::Started { topic, first, detail } => (topic, first, None, detail),
            News::Ended { topic, last } => return self.close(target, topic, last, false),
            News::Lost { topic, last } => return self.close(target, topic, last, true),
        };
        self.latest += 1;
        self.events.push_back(EventRow { id: self.latest, target, topic, first, last, cut: false, detail });
        self.events.back()
    }

    fn close(&mut self, target: i64, topic: Topic, last: Millis, cut: bool) -> Option<&EventRow> {
        let ongoing = |event: &&mut EventRow| event.target == target && event.topic == topic && event.last.is_none();
        let event = self.events.iter_mut().rev().find(ongoing)?;
        // Đồng hồ của máy có thể vừa được chỉnh lùi.
        (event.last, event.cut) = (Some(last.max(event.first)), cut);
        Some(event)
    }

    /// Bỏ bớt những sự việc cũ nhất đã xong.
    pub fn trim(&mut self, most: usize) {
        let mut extra = self.events.len().saturating_sub(most);
        self.events.retain(|event| {
            let dropped = extra > 0 && event.last.is_some();
            extra -= usize::from(dropped);
            !dropped
        });
    }

    pub fn forget(&mut self, target: i64) {
        self.events.retain(|event| event.target != target);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn log_closes_the_right_event() {
        let mut log = Log::default();
        let down = |first| News::Started { topic: Topic::Ping, first, detail: String::new() };
        log.note(1, down(1000));
        log.note(2, down(2000));
        log.note(1, News::Happened { topic: Topic::Route, at: 3000, detail: "7".into() });
        assert_eq!(log.note(1, News::Ended { topic: Topic::Ping, last: 500 }).unwrap().last, Some(1000), "đồng hồ bị chỉnh lùi");
        assert_eq!(log.note(1, News::Ended { topic: Topic::Ping, last: 9000 }), None);
        let short = |log: &Log| log.iter().map(|e| (e.id, e.target, e.first, e.last, e.route())).collect::<Vec<_>>();
        let (one, two, three) = ((1, 1, 1000, Some(1000), None), (2, 2, 2000, None, None), (3, 1, 3000, Some(3000), Some(7)));
        assert_eq!(short(&log), [one, two, three]);
        log.trim(2);
        assert_eq!(short(&log), [two, three]);
        log.trim(1);
        assert_eq!(short(&log), [two], "chưa hết thì không bỏ");
        log.forget(2);
        assert_eq!(short(&log), []);
    }

    #[test]
    fn events_are_told_in_words() {
        let event = |topic, detail: &str| EventRow { id: 1, target: 1, topic, first: 0, last: None, cut: false, detail: detail.into() };
        let words = |topic, detail| event(topic, detail).words(Some("Khác ở hop 3, vẫn 7 hop"));
        assert_eq!(words(Topic::Ping, ""), "mất kết nối");
        assert_eq!(words(Topic::Port(Port::Udp(53)), "không trả lời"), "cổng UDP 53 không trả lời");
        assert_eq!(words(Topic::Slow, "312,4 ms, quá mức 150 ms"), "độ trễ trung bình 312,4 ms, quá mức 150 ms");
        assert_eq!(words(Topic::Loss, "23%, quá mức 10%"), "mất gói 23%, quá mức 10%");
        assert_eq!(words(Topic::Route, "7"), "đổi đường. Khác ở hop 3, vẫn 7 hop");
        assert_eq!(event(Topic::Route, "7").words(None), "đổi đường", "đường cũ đã bị dọn khỏi lịch sử");
    }

    #[test]
    fn topics_survive_the_disk() {
        let ports = [Port::Tcp(443), Port::Udp(65535)].map(Topic::Port);
        for topic in [Topic::Ping, Topic::Route, Topic::Slow, Topic::Loss].into_iter().chain(ports) {
            assert_eq!(Topic::parse(&topic.code()), Some(topic));
        }
        for unknown in ["lạ", "tcp:0", "tcp:65536", "sctp:1", "udp"] {
            assert_eq!(Topic::parse(unknown), None, "{unknown}");
        }
    }
}
