//! Viết các sự việc thành lời cho tin nhắn.

use super::queue::Post;
use crate::NAME;
use crate::alert::{EventRow, Topic};
use crate::format::{capitalized, clock, exact_duration, local, uncapitalized};
use crate::model::Millis;
use crate::{tr, trf};

/// Một sự việc cần kể, kèm những gì phải tra thêm.
#[derive(Clone, Debug)]
pub struct Fact {
    pub post: Post,
    pub host: String,
    /// Đường mới khác đường cũ ở đâu.
    pub change: Option<String>,
}

/// Từ chừng này đích cùng mất kết nối thì kể chung một dòng.
const CROWD: usize = 3;

/// Mỗi chuyện một dòng, dạng `🔴 ai: chuyện gì`. `watched` là số đích đang đo, để nhận ra khi mọi đích cùng mất.
pub fn lines(mut facts: Vec<Fact>, watched: usize, now: Millis) -> Vec<String> {
    facts.sort_by_key(|fact| fact.post.event.first);
    let mut stories: Vec<Story> = Vec::new();
    for fact in facts {
        let is_same = |story: &&mut Story| {
            let (known, new) = (&story.facts[0].post.event, &fact.post.event);
            (known.target, known.topic) == (new.target, new.topic)
        };
        match stories.iter_mut().find(is_same) {
            Some(story) => story.facts.push(fact),
            None => stories.push(Story { facts: vec![fact] }),
        }
    }
    let mut told: Vec<(Millis, String)> = Vec::new();
    for kind in [Outage::Began, Outage::Ended, Outage::Whole] {
        let crowd: Vec<&Story> = stories.iter().filter(|story| story.outage() == Some(kind)).collect();
        let is_everyone = crowd.len() == watched && watched > 1;
        if is_everyone || crowd.len() >= CROWD {
            told.push(tell_together(&crowd, kind, is_everyone, now));
            stories.retain(|story| story.outage() != Some(kind));
        }
    }
    told.extend(stories.iter().map(|story| (story.moment(), story.tell(now))));
    told.sort_by_key(|(at, _)| *at);
    told.into_iter().map(|(_, line)| line).collect()
}

/// Mọi chuyện cùng loại của cùng một đích, cũ trước. Luôn có ít nhất một.
struct Story {
    facts: Vec<Fact>,
}

/// Một lần mất kết nối gọn gàng, có thể kể chung với những đích khác.
#[derive(Clone, Copy, PartialEq, Eq)]
enum Outage {
    Began,
    /// Lúc bắt đầu đã kể rồi.
    Ended,
    /// Bắt đầu và hết trong cùng một tin.
    Whole,
}

impl Story {
    fn latest(&self) -> &Fact {
        &self.facts[self.facts.len() - 1]
    }

    fn first(&self) -> Millis {
        self.facts[0].post.event.first
    }

    /// Lúc xảy ra điều mới nhất, để xếp thứ tự các dòng.
    fn moment(&self) -> Millis {
        let Post { event, fine, .. } = &self.latest().post;
        fine.or(event.last).unwrap_or(event.first)
    }

    fn outage(&self) -> Option<Outage> {
        let [Fact { post, .. }] = &self.facts[..] else { return None };
        if post.event.topic != Topic::Ping || post.event.cut {
            return None;
        }
        Some(match (post.is_over(), post.is_known) {
            (false, _) => Outage::Began,
            (true, true) => Outage::Ended,
            (true, false) => Outage::Whole,
        })
    }

    fn tell(&self, now: Millis) -> String {
        let Fact { post, host, change } = self.latest();
        let Post { event, is_known, fine } = post;
        let mark = match event.topic {
            Topic::Route => "🔶",
            _ if post.is_over() => "🟢",
            Topic::Ping | Topic::Port(_) => "🔴",
            Topic::Slow | Topic::Loss => "🟡",
        };
        let at = |time| at(time, now);
        let (from, times) = (at(self.first()), self.facts.len());
        let Words { what, brief, back, fine: running, already, not_yet } = words(event);
        let what = match (event.topic, event.last) {
            (Topic::Route, _) if times == 1 => {
                let change = change.as_ref().map_or(String::new(), |change| format!(". {change}"));
                trf!("đổi đường lúc {from}{change}", "route changed at {from}{change}")
            }
            (Topic::Route, _) => {
                let change = change.as_ref().map_or(String::new(), |change| trf!(". Lần cuối {}", ". Latest: {}", uncapitalized(change)));
                trf!(
                    "đổi đường {times} lần từ {from} tới {}{change}",
                    "route changed {times} times from {from} to {}{change}",
                    at(event.first)
                )
            }
            (_, None) if times == 1 => trf!("{what} từ {from}", "{what} since {from}"),
            (_, None) => trf!(
                "{brief} {times} lần từ {from}, lần này từ {} {not_yet}",
                "{brief} {times} times since {from}, latest at {}, {not_yet}",
                at(event.first)
            ),
            (_, Some(last)) if event.cut => match fine {
                Some(seen) if times == 1 && *is_known => trf!("{running}, kiểm tra lúc {}", "{running}, checked at {}", at(*seen)),
                Some(seen) if times == 1 => {
                    trf!("{what} từ {from}, kiểm tra lúc {} thì {already}", "{what} since {from}, {already} when checked at {}", at(*seen))
                }
                Some(seen) => trf!(
                    "{brief} {times} lần từ {from}, kiểm tra lúc {} thì {already}",
                    "{brief} {times} times since {from}, {already} when checked at {}",
                    at(*seen)
                ),
                None if times == 1 => trf!(
                    "{what} từ {from}, tới lúc thôi theo dõi ({}) {not_yet}",
                    "{what} since {from}, {not_yet} when monitoring stopped at {}",
                    at(last)
                ),
                None => trf!(
                    "{brief} {times} lần từ {from}, tới lúc thôi theo dõi ({}) {not_yet}",
                    "{brief} {times} times since {from}, {not_yet} when monitoring stopped at {}",
                    at(last)
                ),
            },
            (_, Some(last)) if times == 1 && *is_known => {
                trf!("{back} lúc {}, sau {}", "{back} at {}, after {}", at(last), exact_duration(last - event.first))
            }
            (_, Some(last)) if times == 1 => {
                trf!(
                    "{what} từ {from} tới {} ({}), nay {already}",
                    "{what} from {from} to {} ({}), now {already}",
                    at(last),
                    exact_duration(last - event.first)
                )
            }
            (_, Some(last)) => {
                let length = |fact: &Fact| fact.post.event.last.map_or(0, |last| last - fact.post.event.first);
                let least = if self.facts.iter().any(|fact| fact.post.event.cut) { tr!("ít nhất ", "at least ") } else { "" };
                let total = exact_duration(self.facts.iter().map(length).sum());
                trf!(
                    "{brief} {times} lần từ {from} tới {}, cộng lại {least}{total}, nay {already}",
                    "{brief} {times} times from {from} to {}, {least}{total} in total, now {already}",
                    at(last)
                )
            }
        };
        format!("{mark} {host}: {what}")
    }
}

/// Nhiều đích cùng mất kết nối, hoặc cùng có lại.
fn tell_together(crowd: &[&Story], kind: Outage, is_everyone: bool, now: Millis) -> (Millis, String) {
    let at = |time| at(time, now);
    let first = crowd.iter().map(|story| story.first()).min().unwrap_or_default();
    let last = crowd.iter().map(|story| story.moment()).max().unwrap_or_default();
    let length = exact_duration(last - first);
    let what = match kind {
        Outage::Began => trf!("mất kết nối từ {}", "connection lost since {}", at(first)),
        Outage::Ended => trf!("có kết nối lại lúc {}, sau {length}", "connection restored at {}, after {length}", at(last)),
        Outage::Whole => trf!(
            "mất kết nối từ {} tới {} ({length}), nay đã có lại",
            "connection lost from {} to {} ({length}), now back up",
            at(first),
            at(last)
        ),
    };
    let mark = if kind == Outage::Began { "🔴" } else { "🟢" };
    let who =
        if is_everyone { trf!("Cả {} đích", "All {} targets", crowd.len()) } else { trf!("{} đích", "{} targets", crowd.len()) };
    let guess = if is_everyone && kind != Outage::Ended {
        tr!(", có thể do mạng của máy này", ", possibly this computer's own network")
    } else {
        ""
    };
    let hosts: Vec<&str> = crowd.iter().map(|story| story.facts[0].host.as_str()).collect();
    (last, format!("{mark} {who}: {what}{guess} ({})", hosts.join(", ")))
}

/// Giờ của một sự việc, kèm ngày nếu không phải hôm nay. Tin có thể tới trễ và được đọc trễ, nên không nói "hôm qua".
fn at(time: Millis, now: Millis) -> String {
    clock(time, local(time).date_naive() != local(now).date_naive())
}

/// Cách nói về một loại sự việc.
struct Words {
    /// Chuyện gì, nói đủ.
    what: String,
    /// Nói gọn, khi xảy ra nhiều lần.
    brief: String,
    back: String,
    /// Kiểm tra lại thì thấy thế này.
    fine: String,
    already: &'static str,
    not_yet: &'static str,
}

fn words(event: &EventRow) -> Words {
    let what = event.words(None);
    match event.topic {
        Topic::Port(port) => Words {
            brief: what.clone(),
            what,
            back: trf!("cổng {port} chạy lại", "port {port} is working again"),
            fine: trf!("cổng {port} đang chạy", "port {port} is working"),
            already: tr!("đã chạy lại", "working again"),
            not_yet: tr!("vẫn chưa chạy lại", "still not working"),
        },
        Topic::Slow | Topic::Loss => {
            let subject = if event.topic == Topic::Slow { tr!("độ trễ", "latency") } else { tr!("mất gói", "packet loss") };
            Words {
                what: format!("{what},"),
                brief: trf!("{subject} quá mức", "{subject} over the limit"),
                back: trf!("{subject} xuống lại dưới mức", "{subject} back under the limit"),
                fine: trf!("{subject} đang dưới mức", "{subject} is under the limit"),
                already: tr!("đã xuống lại", "back under the limit"),
                not_yet: tr!("vẫn chưa xuống", "still over the limit"),
            }
        }
        Topic::Ping | Topic::Route => Words {
            brief: what.clone(),
            what,
            back: tr!("có kết nối lại", "connection restored").into(),
            fine: tr!("đang có kết nối", "connected").into(),
            already: tr!("đã có lại", "back up"),
            not_yet: tr!("vẫn chưa có lại", "still down"),
        },
    }
}

/// Độ dài theo cách đếm của Zalo, Telegram và Windows.
fn length(text: &str) -> usize {
    text.encode_utf16().count()
}

/// Ghép các dòng thành một tin dài không quá `most`. Phải bớt dòng nào thì nói là còn bao nhiêu việc nữa.
pub fn fit(lines: &[String], most: usize) -> String {
    let whole = lines.join("\n");
    if length(&whole) <= most {
        return whole;
    }
    let shorter = |kept: usize| {
        trf!("{}\n… và {} việc nữa, xem trong nhật ký", "{}\n… and {} more, see the log", lines[..kept].join("\n"), lines.len() - kept)
    };
    (1..lines.len()).rev().map(shorter).find(|text| length(text) <= most).unwrap_or_else(|| cut(&whole, most))
}

/// Cắt bớt phần cuối cho vừa `most`.
pub fn cut(text: &str, most: usize) -> String {
    if length(text) <= most {
        return text.to_owned();
    }
    let fitting = text.chars().scan(1, |used, letter| {
        *used += letter.len_utf16();
        (*used <= most).then_some(letter)
    });
    fitting.chain(['…']).collect()
}

/// Tiêu đề và nội dung của thông báo trên màn hình. Nội dung dài không quá `most`.
pub fn headline(lines: &[String], most: usize) -> (String, String) {
    if let [only] = lines
        && let Some((who, what)) = only.split_once(": ")
    {
        return (who.to_owned(), cut(&capitalized(what), most));
    }
    let title = if lines.len() > 1 { trf!("{} sự việc mới", "{} new events", lines.len()) } else { NAME.to_owned() };
    (title, fit(lines, most))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::format::{DAY, midnight};
    use crate::lang::testing::in_english;
    use crate::model::Port;

    const WEB: Topic = Topic::Port(Port::Tcp(443));

    /// 14 giờ hôm 26/12/2026, theo giờ của máy.
    fn noon() -> Millis {
        midnight(chrono::NaiveDate::from_ymd_opt(2026, 12, 26).unwrap()) + 14 * 3_600_000
    }

    /// Sự việc bắt đầu và kết thúc sau 14 giờ chừng này giây.
    fn fact(target: i64, topic: Topic, first: i64, last: Option<i64>) -> Fact {
        let host = ["", "a.vn", "b.vn", "c.vn", "d.vn"][target as usize].to_owned();
        let detail = match topic {
            Topic::Port(_) => "bị từ chối",
            Topic::Slow => "312,4 ms, quá mức 150 ms",
            Topic::Loss => "23%, quá mức 10%",
            _ => "",
        };
        let last = last.map(|last| noon() + last * 1000);
        let event = EventRow { id: first, target, topic, first: noon() + first * 1000, last, cut: false, detail: detail.into() };
        Fact { post: Post { event, is_known: false, fine: None }, host, change: None }
    }

    fn known(mut fact: Fact) -> Fact {
        fact.post.is_known = true;
        fact
    }

    /// Bị bỏ dở; `fine` là lúc xem lại thì thấy đã ổn.
    fn cut_short(mut fact: Fact, fine: Option<i64>) -> Fact {
        fact.post.event.cut = true;
        fact.post.fine = fine.map(|fine| noon() + fine * 1000);
        fact
    }

    fn told(facts: Vec<Fact>) -> String {
        lines(facts, 9, noon() + 600_000).join("\n")
    }

    #[test]
    fn beginning_and_end_are_told() {
        let outage = |last| fact(1, Topic::Ping, 130, last);
        assert_eq!(told(vec![outage(None)]), "🔴 a.vn: mất kết nối từ 14:02:10");
        assert_eq!(told(vec![known(outage(Some(320)))]), "🟢 a.vn: có kết nối lại lúc 14:05:20, sau 3 phút 10 giây");
        let port = |last| fact(1, WEB, 130, last);
        assert_eq!(told(vec![port(None)]), "🔴 a.vn: cổng TCP 443 bị từ chối từ 14:02:10");
        assert_eq!(told(vec![known(port(Some(320)))]), "🟢 a.vn: cổng TCP 443 chạy lại lúc 14:05:20, sau 3 phút 10 giây");
        let slow = |last| fact(1, Topic::Slow, 130, last);
        assert_eq!(told(vec![slow(None)]), "🟡 a.vn: độ trễ trung bình 312,4 ms, quá mức 150 ms, từ 14:02:10");
        assert_eq!(told(vec![known(slow(Some(320)))]), "🟢 a.vn: độ trễ xuống lại dưới mức lúc 14:05:20, sau 3 phút 10 giây");
        assert_eq!(told(vec![fact(1, Topic::Loss, 130, None)]), "🟡 a.vn: mất gói 23%, quá mức 10%, từ 14:02:10");
    }

    #[test]
    fn down_and_up_in_one_batch_are_one_line() {
        let whole = |topic| told(vec![fact(1, topic, 130, Some(320))]);
        assert_eq!(whole(Topic::Ping), "🟢 a.vn: mất kết nối từ 14:02:10 tới 14:05:20 (3 phút 10 giây), nay đã có lại");
        assert_eq!(whole(WEB), "🟢 a.vn: cổng TCP 443 bị từ chối từ 14:02:10 tới 14:05:20 (3 phút 10 giây), nay đã chạy lại");
        assert_eq!(whole(Topic::Loss), "🟢 a.vn: mất gói 23%, quá mức 10%, từ 14:02:10 tới 14:05:20 (3 phút 10 giây), nay đã xuống lại");
    }

    #[test]
    fn repeated_trouble_is_summed_up() {
        let two = |last| vec![known(fact(1, Topic::Ping, 10, Some(70))), fact(1, Topic::Ping, 130, last)];
        assert_eq!(told(two(None)), "🔴 a.vn: mất kết nối 2 lần từ 14:00:10, lần này từ 14:02:10 vẫn chưa có lại");
        assert_eq!(told(two(Some(260))), "🟢 a.vn: mất kết nối 2 lần từ 14:00:10 tới 14:04:20, cộng lại 3 phút 10 giây, nay đã có lại");
        let slow = vec![fact(1, Topic::Slow, 10, Some(70)), fact(1, Topic::Slow, 130, Some(190))];
        assert_eq!(told(slow), "🟢 a.vn: độ trễ quá mức 2 lần từ 14:00:10 tới 14:03:10, cộng lại 2 phút, nay đã xuống lại");
        let cut = vec![cut_short(fact(1, Topic::Ping, 10, Some(70)), Some(100)), fact(1, Topic::Ping, 130, Some(190))];
        assert!(told(cut).contains("cộng lại ít nhất 2 phút"));
    }

    #[test]
    fn route_changes_are_told() {
        let change =
            |first| Fact { change: Some("Khác ở hop 3–4, dài hơn 1 hop".into()), ..fact(1, Topic::Route, first, Some(first)) };
        assert_eq!(told(vec![change(10)]), "🔶 a.vn: đổi đường lúc 14:00:10. Khác ở hop 3–4, dài hơn 1 hop");
        assert_eq!(
            told(vec![change(10), change(70), change(130)]),
            "🔶 a.vn: đổi đường 3 lần từ 14:00:10 tới 14:02:10. Lần cuối khác ở hop 3–4, dài hơn 1 hop"
        );
        assert_eq!(told(vec![fact(1, Topic::Route, 10, Some(10))]), "🔶 a.vn: đổi đường lúc 14:00:10");
    }

    #[test]
    fn interrupted_outages_are_told() {
        let outage = |fine| cut_short(fact(1, Topic::Ping, 130, Some(320)), fine);
        assert_eq!(told(vec![outage(None)]), "🔴 a.vn: mất kết nối từ 14:02:10, tới lúc thôi theo dõi (14:05:20) vẫn chưa có lại");
        assert_eq!(told(vec![outage(Some(400))]), "🟢 a.vn: mất kết nối từ 14:02:10, kiểm tra lúc 14:06:40 thì đã có lại");
        assert_eq!(told(vec![known(outage(Some(400)))]), "🟢 a.vn: đang có kết nối, kiểm tra lúc 14:06:40");
        let port = known(cut_short(fact(1, WEB, 130, Some(320)), Some(400)));
        assert_eq!(told(vec![port]), "🟢 a.vn: cổng TCP 443 đang chạy, kiểm tra lúc 14:06:40");
        let two = |fine| vec![fact(1, Topic::Ping, 10, Some(70)), outage(fine)];
        assert_eq!(told(two(None)), "🔴 a.vn: mất kết nối 2 lần từ 14:00:10, tới lúc thôi theo dõi (14:05:20) vẫn chưa có lại");
        assert_eq!(told(two(Some(400))), "🟢 a.vn: mất kết nối 2 lần từ 14:00:10, kiểm tra lúc 14:06:40 thì đã có lại");
    }

    #[test]
    fn many_targets_down_are_one_line() {
        let down = |target| fact(target, Topic::Ping, 130 + target, None);
        assert_eq!(told(vec![down(3), down(1), down(2)]), "🔴 3 đích: mất kết nối từ 14:02:11 (a.vn, b.vn, c.vn)");
        assert_eq!(told(vec![down(1), down(2)]).lines().count(), 2, "ít đích thì mỗi đích một dòng");
        let all = |facts| lines(facts, 2, noon()).join("\n");
        assert_eq!(all(vec![down(1), down(2)]), "🔴 Cả 2 đích: mất kết nối từ 14:02:11, có thể do mạng của máy này (a.vn, b.vn)");
        assert_eq!(lines(vec![down(1)], 1, noon()), ["🔴 a.vn: mất kết nối từ 14:02:11"], "chỉ có một đích thì không biết được");

        let back = |target| fact(target, Topic::Ping, 130 + target, Some(320 + target));
        let group = vec![known(back(1)), known(back(2)), known(back(3)), fact(4, Topic::Ping, 330, None)];
        let expected = "🟢 3 đích: có kết nối lại lúc 14:05:23, sau 3 phút 12 giây (a.vn, b.vn, c.vn)\n🔴 d.vn: mất kết nối từ 14:05:30";
        assert_eq!(told(group), expected);
        let whole =
            "🟢 Cả 2 đích: mất kết nối từ 14:02:11 tới 14:05:22 (3 phút 11 giây), nay đã có lại, có thể do mạng của máy này (a.vn, b.vn)";
        assert_eq!(all(vec![back(1), back(2)]), whole);
        let both = "🟢 Cả 2 đích: có kết nối lại lúc 14:05:22, sau 3 phút 11 giây (a.vn, b.vn)";
        assert_eq!(all(vec![known(back(1)), known(back(2))]), both, "lúc mất đã đoán rồi, có lại thì thôi");
    }

    #[test]
    fn only_plain_outages_are_told_together() {
        let ports = (1..=3).map(|target| fact(target, WEB, 130, None)).collect();
        assert_eq!(told(ports).lines().count(), 3, "cổng thì mỗi đích một dòng");
        let left = (1..=3).map(|target| cut_short(fact(target, Topic::Ping, 130, Some(320)), None)).collect();
        assert_eq!(told(left).lines().count(), 3, "bỏ dở thì không biết nay ra sao, nên không kể chung");
    }

    #[test]
    fn different_stories_stay_apart_in_order() {
        let facts = vec![fact(2, Topic::Ping, 200, None), fact(1, WEB, 100, None), known(fact(1, Topic::Ping, 10, Some(150)))];
        let expected = "🔴 a.vn: cổng TCP 443 bị từ chối từ 14:01:40\n🟢 a.vn: có kết nối lại lúc 14:02:30, sau 2 phút 20 giây\n🔴 b.vn: mất kết nối từ 14:03:20";
        assert_eq!(told(facts), expected);
        let checked = known(cut_short(fact(1, Topic::Ping, 10, Some(20)), Some(300)));
        let told = told(vec![checked, fact(2, Topic::Ping, 200, None)]);
        assert!(told.starts_with("🔴 b.vn") && told.ends_with("🟢 a.vn: đang có kết nối, kiểm tra lúc 14:05:00"), "{told}");
    }

    #[test]
    fn other_days_carry_the_date() {
        let late = lines(vec![fact(1, Topic::Ping, 130, Some(320))], 9, noon() + DAY);
        assert_eq!(late, ["🟢 a.vn: mất kết nối từ 26/12 14:02:10 tới 26/12 14:05:20 (3 phút 10 giây), nay đã có lại"]);
    }

    #[test]
    fn long_news_is_cut_with_a_count() {
        let lines: Vec<String> = (0..100).map(|index| format!("🔴 may-{index}.vn: mất kết nối từ 14:02:10")).collect();
        let text = fit(&lines, 2000);
        let kept = text.lines().count() - 1;
        assert!(length(&text) <= 2000 && length(&text) > 1900, "{}", length(&text));
        assert!(text.ends_with(&format!("\n… và {} việc nữa, xem trong nhật ký", 100 - kept)), "{text}");
        assert_eq!(fit(&lines[..2], 2000), lines[..2].join("\n"));
        let long = [format!("🔴 {}", "đ".repeat(3000))];
        assert_eq!(length(&fit(&long, 2000)), 2000);
        assert_eq!(cut("🔴🔴🔴", 5), "🔴🔴…", "không cắt đôi một hình");
        assert_eq!(cut("vừa đủ", 6), "vừa đủ");
    }

    #[test]
    fn notification_has_a_title() {
        let line = |text: &str| text.to_owned();
        let one = [line("🔴 a.vn: cổng TCP 443 bị từ chối từ 14:02:10")];
        assert_eq!(headline(&one, 99), (line("🔴 a.vn"), line("Cổng TCP 443 bị từ chối từ 14:02:10")));
        assert_eq!(headline(&one, 9).1, "Cổng TCP…");
        let two = [line("🔴 a.vn: mất kết nối"), line("🔴 b.vn: mất kết nối")];
        assert_eq!(headline(&two, 99), (line("2 sự việc mới"), line("🔴 a.vn: mất kết nối\n🔴 b.vn: mất kết nối")));
        let three = [two[0].clone(), two[1].clone(), line("🔴 c.vn: mất kết nối")];
        assert_eq!(headline(&three, 60).1, "🔴 a.vn: mất kết nối\n… và 2 việc nữa, xem trong nhật ký");
        assert_eq!(headline(&[line("Tin thử")], 99), (line(NAME), line("Tin thử")));
    }

    /// Dữ liệu cất bằng tiếng Việt vẫn kể được bằng tiếng Anh.
    #[test]
    fn stories_are_told_in_english_too() {
        let told = |facts: Vec<Fact>| in_english(&[], || told(facts));
        let outage = |last| fact(1, Topic::Ping, 130, last);
        assert_eq!(told(vec![outage(None)]), "🔴 a.vn: connection lost since 14:02:10");
        assert_eq!(told(vec![known(outage(Some(320)))]), "🟢 a.vn: connection restored at 14:05:20, after 3 min 10 s");
        assert_eq!(told(vec![outage(Some(320))]), "🟢 a.vn: connection lost from 14:02:10 to 14:05:20 (3 min 10 s), now back up");
        assert_eq!(told(vec![fact(1, WEB, 130, None)]), "🔴 a.vn: port TCP 443 refused the connection since 14:02:10");
        assert_eq!(told(vec![fact(1, Topic::Slow, 130, None)]), "🟡 a.vn: average latency 312.4 ms, over the 150 ms limit, since 14:02:10");
        for topic in [Topic::Ping, WEB, Topic::Slow, Topic::Loss, Topic::Route] {
            for (last, fine) in [(None, None), (Some(200), None), (Some(200), Some(260))] {
                for facts in [vec![fact(1, topic, 130, last)], vec![fact(1, topic, 10, Some(70)), fact(1, topic, 130, last)]] {
                    let told_plain = told(facts.clone());
                    assert!(told_plain.contains("a.vn: "));
                    told(
                        facts
                            .into_iter()
                            .map(|fact| if fact.post.event.last.is_some() { known(cut_short(fact, fine)) } else { fact })
                            .collect(),
                    );
                }
            }
        }
        for last in [None, Some(320)] {
            told((1..=3).map(|target| fact(target, Topic::Ping, 130, last)).collect());
        }
    }
}
