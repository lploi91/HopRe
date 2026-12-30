//! Viết số và thời gian theo cách quen thuộc của người đọc: ở Việt Nam, hoặc trong tiếng Anh.

use crate::model::Millis;
use crate::{tr, trf};
use chrono::{DateTime, Datelike, Local, NaiveDate, NaiveTime, TimeDelta, TimeZone};

pub const SECOND: Millis = 1000;
pub const MINUTE: Millis = 60 * SECOND;
pub const HOUR: Millis = 60 * MINUTE;
pub const DAY: Millis = 24 * HOUR;

/// Độ trễ tính bằng mili giây, ví dụ `6,1`, tiếng Anh là `6.1`.
pub fn ms(us: u32) -> String {
    decimal(format!("{:.1}", f64::from(us) / 1000.0))
}

/// Đổi dấu thập phân của một số do Rust viết ra.
fn decimal(number: String) -> String {
    tr!(number.replace('.', ","), number)
}

/// Số giây của một nhịp đo, ví dụ `2,5`.
pub fn seconds(ms: u32) -> String {
    decimal(format!("{}", f64::from(ms) / 1000.0))
}

/// Như [`ms`], `–` là không có số đo.
pub fn ms_or_dash(us: Option<u32>) -> String {
    us.map_or("–".to_owned(), ms)
}

/// Số đếm, nhóm ba chữ số cho dễ đọc: `1.439`, tiếng Anh là `1,439`.
pub fn count(number: u32) -> String {
    let digits = number.to_string();
    let groups: Vec<&str> = digits.as_bytes().rchunks(3).rev().map(|group| std::str::from_utf8(group).unwrap_or_default()).collect();
    groups.join(tr!(".", ","))
}

/// `loss` từ 0 tới 1. Có mất dù ít cũng không bao giờ viết thành `0%`, và ngược lại với `100%`.
pub fn percent(loss: f32) -> String {
    let percent = loss * 100.0;
    if percent <= 0.0 {
        "0%".into()
    } else if percent < 0.1 {
        tr!("<0,1%", "<0.1%").into()
    } else if percent < 10.0 {
        let text = format!("{percent:.1}");
        decimal(format!("{}%", text.strip_suffix(".0").unwrap_or(&text)))
    } else {
        format!("{}%", percent.round().min(if loss < 1.0 { 99.0 } else { 100.0 }))
    }
}

/// Viết hoa chữ cái đầu.
pub fn capitalized(text: &str) -> String {
    let mut letters = text.chars();
    letters.next().map_or(String::new(), |first| first.to_uppercase().chain(letters).collect())
}

/// Viết thường chữ cái đầu, để đặt vào giữa câu.
pub fn uncapitalized(text: &str) -> String {
    let mut letters = text.chars();
    letters.next().map_or(String::new(), |first| first.to_lowercase().chain(letters).collect())
}

/// `14:02:10` nếu là hôm nay, xa hơn thì kèm ngày.
pub fn moment(at: Millis, now: Millis) -> String {
    let (at, now) = (local(at), local(now));
    let (day, today) = (at.date_naive(), now.date_naive());
    let pattern = if day == today {
        "%H:%M:%S"
    } else if day.succ_opt() == Some(today) {
        tr!("hôm qua %H:%M", "yesterday %H:%M")
    } else if day.year() == today.year() {
        tr!("%-d/%-m %H:%M", "%-d %b %H:%M")
    } else {
        tr!("%-d/%-m/%Y %H:%M", "%-d %b %Y %H:%M")
    };
    at.format(pattern).to_string()
}

pub(crate) fn local(at: Millis) -> DateTime<Local> {
    Local.timestamp_millis_opt(at).single().unwrap_or_default()
}

/// Đầu ngày. Có nơi đổi giờ mùa hè đúng nửa đêm, khi đó ngày bắt đầu từ 1 giờ.
pub(crate) fn midnight(date: NaiveDate) -> Millis {
    let start = |hour| Local.from_local_datetime(&date.and_hms_opt(hour, 0, 0)?).earliest();
    (0..3).find_map(start).unwrap_or_default().timestamp_millis()
}

/// Giờ đủ tới giây; kèm ngày khi chỗ viết trải qua nhiều ngày.
pub fn clock(at: Millis, with_day: bool) -> String {
    local(at).format(if with_day { tr!("%-d/%-m %H:%M:%S", "%-d %b %H:%M:%S") } else { "%H:%M:%S" }).to_string()
}

/// Đầy đủ ngày giờ, cũng là dạng để gõ vào: `26/12/2026 08:00`, tiếng Anh là `26 Dec 2026 08:00`.
pub fn exact(at: Millis) -> String {
    local(at).format(tr!("%-d/%-m/%Y %H:%M", "%-d %b %Y %H:%M")).to_string()
}

/// Đang đọc đầu nào của một khoảng. Chỉ gõ ngày thì khoảng bắt đầu từ 0 giờ, hoặc kết thúc lúc 24 giờ ngày đó.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Edge {
    Start,
    End,
}

/// Hiểu những cách viết quen tay: `26/12/2026 08:00`, `26/12 8h30`, `26/12`, `8h`, và `26 Dec 2026 08:00`. Đang dùng tiếng
/// nào cũng hiểu mọi cách.
pub fn parse_moment(text: &str, now: Millis, edge: Edge) -> Option<Millis> {
    let today = local(now).date_naive();
    let (mut date, mut seconds) = (None, None);
    for word in words(text) {
        match (parse_time(&word), parse_date(&word, today)) {
            (Some(found), _) if seconds.is_none() => seconds = Some(found),
            (None, Some(found)) if date.is_none() => date = Some(found),
            _ => return None,
        }
    }
    let seconds = match (date, seconds, edge) {
        (None, None, _) => return None,
        (_, Some(seconds), _) => seconds,
        (Some(_), None, Edge::Start) => 0,
        (Some(_), None, Edge::End) => DAY / SECOND,
    };
    let at = date.unwrap_or(today).and_time(NaiveTime::MIN).checked_add_signed(TimeDelta::seconds(seconds))?;
    Some(Local.from_local_datetime(&at).earliest()?.timestamp_millis())
}

/// Tách các từ, và gom ngày viết bằng tên tháng tiếng Anh thành một từ: `26 Dec 2026` thành `26/12/2026`.
fn words(text: &str) -> Vec<String> {
    const MONTHS: [&str; 12] =
        ["january", "february", "march", "april", "may", "june", "july", "august", "september", "october", "november", "december"];
    let mut words: Vec<String> = text.split([' ', ',', '\t']).filter(|word| !word.is_empty()).map(str::to_owned).collect();
    let month = |word: &String| {
        let name = word.trim_end_matches('.').to_lowercase();
        MONTHS.iter().position(|month| name.len() >= 3 && month.starts_with(&name))
    };
    let Some((at, month)) = words.iter().enumerate().find_map(|(at, word)| Some((at, month(word)? + 1))) else { return words };
    let is_number = |word: Option<&String>| word.is_some_and(|word| word.parse::<u16>().is_ok());
    // Người Anh viết ngày trước tháng, người Mỹ viết tháng trước.
    let day = if at > 0 && is_number(words.get(at - 1)) { at - 1 } else { at + 1 };
    if !is_number(words.get(day)) {
        return words;
    }
    let year = day.max(at) + 1;
    let has_year = is_number(words.get(year));
    let date = if has_year { format!("{}/{month}/{}", words[day], words[year]) } else { format!("{}/{month}", words[day]) };
    words.splice(day.min(at)..year + usize::from(has_year), [date]);
    words
}

/// Số giây kể từ nửa đêm. `24:00` là cuối ngày.
fn parse_time(word: &str) -> Option<i64> {
    let (hour, rest) = word.split_once([':', 'h', 'H'])?;
    let mut parts = vec![hour];
    parts.extend(rest.split(':').filter(|part| !part.is_empty()));
    let parts = parts.into_iter().map(|part| part.parse::<u8>().ok()).collect::<Option<Vec<_>>>()?;
    let (hour, minute, second) = match parts[..] {
        [hour] => (hour, 0, 0),
        [hour, minute] => (hour, minute, 0),
        [hour, minute, second] => (hour, minute, second),
        _ => return None,
    };
    let seconds = i64::from(hour) * 3600 + i64::from(minute) * 60 + i64::from(second);
    (minute < 60 && second < 60 && seconds <= DAY / SECOND).then_some(seconds)
}

/// Không ghi năm thì là năm nay, trừ khi như thế lại rơi vào tương lai xa.
fn parse_date(word: &str, today: NaiveDate) -> Option<NaiveDate> {
    let parts = word.split(['/', '-', '.']).map(|part| part.parse::<i32>().ok()).collect::<Option<Vec<_>>>()?;
    let date = |year, month: i32, day: i32| NaiveDate::from_ymd_opt(year, month.try_into().ok()?, day.try_into().ok()?);
    match parts[..] {
        [year, month, day] if year > 31 => date(year, month, day),
        [day, month, year] => date(if year < 100 { 2000 + year } else { year }, month, day),
        [day, month] => date(today.year(), month, day)
            .filter(|found| *found - today <= TimeDelta::days(31))
            .or_else(|| date(today.year() - 1, month, day)),
        _ => None,
    }
}

/// Ví dụ `45 giây`, `12 phút`, `3 giờ 5 phút`, `4 ngày 2 giờ`. Tiếng Anh thì viết tắt: `45 s`, `12 min`, `3 h 5 min`, `4 d 2 h`.
pub fn duration(length: Millis) -> String {
    let (seconds, minutes, hours, days) = (length / SECOND, length / MINUTE, length / HOUR, length / DAY);
    let [day, hour, minute, second] = tr!(["ngày", "giờ", "phút", "giây"], ["d", "h", "min", "s"]);
    let (large, small) = if days > 0 {
        ((days, day), (hours % 24, hour))
    } else if hours > 0 {
        ((hours, hour), (minutes % 60, minute))
    } else if minutes > 0 {
        ((minutes, minute), (0, ""))
    } else {
        ((seconds, second), (0, ""))
    };
    let text = format!("{} {}", large.0, large.1);
    if small.0 > 0 { format!("{text} {} {}", small.0, small.1) } else { text }
}

/// Như [`duration`], nhưng dưới một giờ thì có cả giây: `5 phút 12 giây`.
pub fn exact_duration(length: Millis) -> String {
    let (minutes, seconds) = (length / MINUTE, length % MINUTE / SECOND);
    if (1..60).contains(&minutes) && seconds > 0 {
        trf!("{minutes} phút {seconds} giây", "{minutes} min {seconds} s")
    } else {
        duration(length)
    }
}

/// Các mốc tròn giờ trên trục thời gian, nhiều nhất `most` mốc.
pub fn time_ticks(from: Millis, to: Millis, most: usize) -> Vec<(Millis, String)> {
    const MINUTES: [Millis; 12] = [1, 2, 5, 10, 15, 30, 60, 120, 180, 360, 720, 1440];
    let fits = |step: &Millis| (to - from) / step <= most as Millis;
    let Some(step) = MINUTES.map(|minutes| minutes * MINUTE).into_iter().find(fits) else { return day_ticks(from, to, most) };
    // Làm tròn theo giờ địa phương, để mốc một ngày rơi đúng nửa đêm.
    let offset = Millis::from(local(from).offset().local_minus_utc()) * SECOND;
    let first = (from + offset).div_euclid(step) + 1;
    let ticks = (first..).map(|index| index * step - offset).take_while(|at| *at < to);
    let label = |at: Millis| {
        let midnight = (at + offset) % DAY == 0;
        local(at).format(if midnight { tr!("%-d/%-m", "%-d %b") } else { "%H:%M" }).to_string()
    };
    ticks.map(|at| (at, label(at))).collect()
}

/// Mốc cách nhau nhiều ngày: các ngày chẵn, ngày chia hết cho 5 hoặc 10; dài hơn nữa thì đầu tháng.
fn day_ticks(from: Millis, to: Millis, most: usize) -> Vec<(Millis, String)> {
    let few = |days: i64| (to - from) / DAY / days <= most as i64;
    let days = [2, 5, 10].into_iter().find(|days| few(i64::from(*days)));
    let months = [1, 2, 3, 6].into_iter().find(|months| few(30 * i64::from(*months))).unwrap_or(12);
    let wanted = |date: &NaiveDate| match days {
        Some(days) => date.day().is_multiple_of(days),
        None => date.day() == 1 && date.month0().is_multiple_of(months),
    };
    let nights = local(from).date_naive().iter_days().skip(1).map(|date| (midnight(date), date)).take_while(|(at, _)| *at < to);
    nights.filter(|(_, date)| wanted(date)).map(|(at, date)| (at, date.format(tr!("%-d/%-m", "%-d %b")).to_string())).collect()
}

/// Thang đo bắt đầu từ 0, chia vạch theo số tròn.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Scale {
    pub top: f32,
    pub step: f32,
}

impl Scale {
    pub fn covering(max: f32) -> Self {
        let max = max.max(1.0);
        let rough = max / 4.0;
        let magnitude = 10_f32.powf(rough.log10().floor());
        let step = [1.0, 2.0, 5.0, 10.0].map(|n| n * magnitude).into_iter().find(|step| *step >= rough).unwrap_or(max);
        Self { top: (max / step).ceil() * step, step }
    }

    /// Giá trị và chữ của từng vạch, kể cả vạch 0.
    pub fn ticks(&self) -> impl Iterator<Item = (f32, String)> {
        let Self { top, step } = *self;
        let label = |value: f32| if value.fract() == 0.0 { format!("{value}") } else { decimal(format!("{value:.1}")) };
        (0..=(top / step).round() as u32).map(move |index| (index as f32 * step, label(index as f32 * step)))
    }

    /// Những vạch được ghi số trên trục dài `length`, hai số cách nhau ít nhất `least`. Luôn có số 0 và
    /// số cuối, số cuối kèm đơn vị.
    pub fn labels(&self, length: f32, least: f32) -> Vec<(f32, String)> {
        let far = |from: f32, to: f32| (to - from) / self.top * length >= least;
        let mut written: Vec<(f32, String)> = Vec::new();
        for (value, text) in self.ticks() {
            if written.last().is_none_or(|(last, _)| far(*last, value) && far(value, self.top)) {
                written.push((value, text));
            }
        }
        written.push((self.top, self.ticks().last().map_or(String::new(), |(_, text)| format!("{text} ms"))));
        written
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::lang::{Lang, with_lang};

    fn at(year: i32, month: u32, day: u32, hour: u32, minute: u32, second: u32) -> Millis {
        Local.with_ymd_and_hms(year, month, day, hour, minute, second).unwrap().timestamp_millis()
    }

    #[test]
    fn numbers_use_a_decimal_comma() {
        assert_eq!([0, 349, 6_120, 154_160].map(ms), ["0,0", "0,3", "6,1", "154,2"]);
        assert_eq!(ms_or_dash(None), "–");
        assert_eq!([0, 999, 1000, 1_234_567].map(count), ["0", "999", "1.000", "1.234.567"]);
    }

    #[test]
    fn percent_never_hides_a_loss() {
        assert_eq!([0.0, 0.0004, 0.004, 0.0326, 0.123, 0.999, 1.0].map(percent), ["0%", "<0,1%", "0,4%", "3,3%", "12%", "99%", "100%"]);
        assert_eq!(percent(0.05), "5%");
    }

    #[test]
    fn moments_mention_the_day_only_when_needed() {
        let now = at(2026, 12, 26, 15, 0, 0);
        assert_eq!(moment(at(2026, 12, 26, 14, 2, 10), now), "14:02:10");
        assert_eq!(moment(at(2026, 12, 25, 23, 59, 0), now), "hôm qua 23:59");
        assert_eq!(moment(at(2026, 12, 3, 9, 5, 0), now), "3/12 09:05");
        assert_eq!(moment(at(2025, 12, 26, 9, 5, 0), now), "26/12/2025 09:05");
    }

    #[test]
    fn durations_keep_the_two_largest_units() {
        let cases = [(400, "0 giây"), (45 * SECOND, "45 giây"), (12 * MINUTE + 30 * SECOND, "12 phút"), (3 * HOUR, "3 giờ")];
        let more = [(3 * HOUR + 5 * MINUTE, "3 giờ 5 phút"), (4 * DAY + 2 * HOUR, "4 ngày 2 giờ"), (9 * DAY, "9 ngày")];
        for (length, text) in cases.into_iter().chain(more) {
            assert_eq!(duration(length), text);
        }
    }

    #[test]
    fn time_ticks_fall_on_round_local_times() {
        let labels = |from, to, most| time_ticks(from, to, most).into_iter().map(|(_, text)| text).collect::<Vec<_>>();
        let start = at(2026, 12, 26, 14, 1, 7);
        assert_eq!(labels(start, start + 10 * MINUTE, 6), ["14:02", "14:04", "14:06", "14:08", "14:10"]);
        let evening = at(2026, 12, 26, 20, 0, 1);
        assert_eq!(labels(evening, evening + 6 * HOUR, 8), ["21:00", "22:00", "23:00", "27/12", "01:00", "02:00"]);
        assert_eq!(labels(evening, evening + 7 * DAY, 8).len(), 7);
        assert_eq!(time_ticks(start, start + 10 * MINUTE, 6)[0].0, at(2026, 12, 26, 14, 2, 0));
    }

    #[test]
    fn many_days_have_few_ticks() {
        let labels = |from, to, most| time_ticks(from, to, most).into_iter().map(|(_, text)| text).collect::<Vec<_>>();
        let (month, next) = (at(2026, 12, 1, 0, 0, 0), at(2027, 1, 1, 0, 0, 0));
        assert_eq!(labels(month, next, 8), ["5/12", "10/12", "15/12", "20/12", "25/12", "30/12"]);
        assert_eq!(labels(month, next, 16).len(), 15, "các ngày chẵn");
        assert_eq!(labels(at(2026, 1, 1, 0, 0, 0), next, 12)[..2], ["1/2", "1/3"]);
        assert_eq!(labels(at(2026, 1, 1, 0, 0, 0), next, 4), ["1/4", "1/7", "1/10"]);
        assert_eq!(time_ticks(month, next, 8)[0].0, at(2026, 12, 5, 0, 0, 0));
    }

    #[test]
    fn typed_moments() {
        let now = at(2026, 12, 26, 15, 0, 0);
        let read = |text: &str| parse_moment(text, now, Edge::Start);
        for text in ["25/12/2026 08:30", "25/12/2026 8h30", "25/12 08:30", " 08:30  25/12 ", "2026-12-25 08:30", "25-12-26 08:30:00"] {
            assert_eq!(read(text), Some(at(2026, 12, 25, 8, 30, 0)), "{text}");
        }
        assert_eq!((read("8h"), read("8h05")), (Some(at(2026, 12, 26, 8, 0, 0)), Some(at(2026, 12, 26, 8, 5, 0))), "chỉ có giờ là hôm nay");
        assert_eq!(
            (read("25/12"), parse_moment("25/12", now, Edge::End)),
            (Some(at(2026, 12, 25, 0, 0, 0)), Some(at(2026, 12, 26, 0, 0, 0)))
        );
        assert_eq!(read("25/12 24:00"), read("26/12"));
        assert_eq!(read(&exact(at(2026, 3, 1, 9, 5, 0))), Some(at(2026, 3, 1, 9, 5, 0)));
    }

    #[test]
    fn date_without_a_year_is_not_far_ahead() {
        let january = at(2027, 1, 5, 9, 0, 0);
        let read = |text, now| parse_moment(text, now, Edge::Start);
        assert_eq!(read("28/12", january), Some(at(2026, 12, 28, 0, 0, 0)));
        assert_eq!(read("31/12", at(2026, 12, 26, 9, 0, 0)), Some(at(2026, 12, 31, 0, 0, 0)), "cuối tháng này");
        assert_eq!(read("29/2", at(2025, 1, 5, 0, 0, 0)), Some(at(2024, 2, 29, 0, 0, 0)));
    }

    #[test]
    fn wrong_moments_are_refused() {
        let now = at(2026, 12, 26, 15, 0, 0);
        for text in "|  |abc|32/12|25/13|25/12 25:00|25/12 08:60|8|25/12 26/12|8h 9h|24:01|25/12/2026/1|-1/12|h30".split('|') {
            assert_eq!(parse_moment(text, now, Edge::Start), None, "{text:?}");
        }
    }

    #[test]
    fn scales_end_on_a_round_number() {
        let scale = |max| (Scale::covering(max).top, Scale::covering(max).step);
        assert_eq!([6.1, 28.0, 30.0, 104.0, 1900.0].map(scale), [(8.0, 2.0), (30.0, 10.0), (30.0, 10.0), (150.0, 50.0), (2000.0, 500.0)]);
        assert_eq!(scale(0.0), (1.0, 0.5), "mạng quá nhanh vẫn có thang");
        let labels = |max| Scale::covering(max).ticks().map(|(_, text)| text).collect::<Vec<_>>();
        assert_eq!(labels(28.0), ["0", "10", "20", "30"]);
        assert_eq!(labels(0.3), ["0", "0,5", "1"]);
    }

    #[test]
    fn crowded_labels_are_left_out() {
        let written = |length, least| Scale::covering(30.0).labels(length, least).into_iter().map(|(_, text)| text).collect::<Vec<_>>();
        assert_eq!(written(300.0, 50.0), ["0", "10", "20", "30 ms"]);
        assert_eq!(written(60.0, 50.0), ["0", "30 ms"]);
        assert_eq!(Scale::covering(75.0).labels(100.0, 30.0), [(0.0, "0".into()), (40.0, "40".into()), (80.0, "80 ms".into())]);
    }

    #[test]
    fn english_has_its_own_way_of_writing() {
        with_lang(Lang::En, || {
            assert_eq!(
                (ms(6_120), count(1_234_567), percent(0.0004), percent(0.0326)),
                ("6.1".into(), "1,234,567".into(), "<0.1%".into(), "3.3%".into())
            );
            assert_eq!((percent(0.05), seconds(2500), seconds(5000)), ("5%".into(), "2.5".into(), "5".into()));
            let now = at(2026, 12, 26, 15, 0, 0);
            assert_eq!(moment(at(2026, 12, 25, 23, 59, 0), now), "yesterday 23:59");
            assert_eq!(moment(at(2026, 12, 3, 9, 5, 0), now), "3 Dec 09:05");
            assert_eq!(moment(at(2025, 12, 26, 9, 5, 0), now), "26 Dec 2025 09:05");
            assert_eq!(clock(now, true), "26 Dec 15:00:00");
            assert_eq!([45 * SECOND, 3 * HOUR + 5 * MINUTE, 4 * DAY + 2 * HOUR].map(duration), ["45 s", "3 h 5 min", "4 d 2 h"]);
            assert_eq!(exact_duration(5 * MINUTE + 12 * SECOND), "5 min 12 s");
            assert_eq!(time_ticks(at(2026, 12, 26, 23, 0, 1), at(2026, 12, 27, 0, 30, 0), 1)[0].1, "27 Dec");
        });
    }

    /// Chữ hiện sẵn trong ô nhập phải đọc lại được, và ai quen viết kiểu nào thì cứ viết kiểu ấy.
    #[test]
    fn dates_with_month_names_are_understood() {
        let now = at(2026, 12, 26, 15, 0, 0);
        let read = |text: &str| parse_moment(text, now, Edge::Start);
        for lang in Lang::ALL {
            for moment in [at(2026, 12, 26, 8, 0, 0), at(2025, 5, 1, 23, 59, 0)] {
                assert_eq!(with_lang(lang, || read(&exact(moment))), Some(moment));
            }
        }
        let wanted = Some(at(2026, 12, 3, 8, 30, 0));
        for text in ["3 Dec 2026 08:30", "Dec 3, 2026 8:30", "3 december 8:30", "8:30 3 dec.", "3/12 8h30"] {
            assert_eq!(read(text), wanted, "{text}");
        }
        for wrong in ["Dec", "Dec 2026", "32 Dec", "3 Dex 2026", "3 Dec 4 Dec"] {
            assert_eq!(read(wrong), None, "{wrong}");
        }
    }
}
