//! Báo cáo của một khoảng thời gian: chọn khoảng theo lịch, gọi tên nó, và gom những lần mất kết nối trong đó.

pub mod file;
pub mod page;
pub mod table;

use crate::alert::{EventRow, Rules, Topic};
use crate::format::{self, HOUR, SECOND};
use crate::lang::{Lang, lang};
use crate::model::Millis;
use crate::store::{RouteRow, TargetRow};
use crate::{tr, trf};
use chrono::{Datelike, Months};
use std::collections::HashMap;
use std::net::IpAddr;
use std::ops::Range;

/// Một đích cần đưa vào tệp CSV hoặc trang HTML, chép riêng để ghi được ở luồng khác.
#[derive(Clone, Debug)]
pub struct Source {
    pub row: TargetRow,
    pub routes: Vec<RouteRow>,
    pub rules: Rules,
    pub names: HashMap<IpAddr, Option<String>>,
    /// Các đồ thị cần có: số thứ tự hop bắt đầu từ 0, `None` là đích.
    pub graphs: Vec<Option<usize>>,
    pub shows_changes: bool,
}

/// Đường đang dùng lúc `at`. Trước lần đo đầu tiên thì lấy đường đầu tiên.
pub fn route_at(routes: &[RouteRow], at: Millis) -> Option<&RouteRow> {
    routes.iter().rfind(|row| row.first <= at).or(routes.first())
}

/// Chọn khoảng theo lịch.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Unit {
    Hour,
    Day,
    Month,
}

impl Unit {
    pub const ALL: [Self; 3] = [Self::Hour, Self::Day, Self::Month];

    pub fn name(self) -> &'static str {
        match self {
            Self::Hour => tr!("Giờ", "Hour"),
            Self::Day => tr!("Ngày", "Day"),
            Self::Month => tr!("Tháng", "Month"),
        }
    }

    /// Giờ, ngày hoặc tháng có chứa `at`, theo đồng hồ của máy này.
    pub fn around(self, at: Millis) -> Range<Millis> {
        let time = format::local(at);
        let day = time.date_naive();
        match self {
            Self::Hour => {
                let start = at - (at + Millis::from(time.offset().local_minus_utc()) * SECOND).rem_euclid(HOUR);
                start..start + HOUR
            }
            Self::Day => format::midnight(day)..day.succ_opt().map_or(at, format::midnight),
            Self::Month => {
                let first = day.with_day(1).unwrap_or(day);
                format::midnight(first)..first.checked_add_months(Months::new(1)).map_or(at, format::midnight)
            }
        }
    }

    /// Khoảng liền trước hoặc liền sau.
    pub fn step(self, range: &Range<Millis>, forward: bool) -> Range<Millis> {
        self.around(if forward { range.end } else { range.start - 1 })
    }

    /// Khoảng này đúng bằng một giờ, một ngày hay một tháng nào không.
    fn of(range: &Range<Millis>) -> Option<Self> {
        Self::ALL.into_iter().find(|unit| unit.around(range.start) == *range)
    }
}

/// Ví dụ, bằng tiếng Việt: `Tháng 12/2026`, `Thứ Bảy 26/12/2026`, `10:00 – 11:00, thứ Bảy 26/12/2026`. Khoảng lẻ thì ghi rõ hai đầu.
pub fn title(range: &Range<Millis>) -> String {
    let (start, end) = (format::local(range.start), format::local(range.end));
    let weekday = ["Hai", "Ba", "Tư", "Năm", "Sáu", "Bảy"].get(start.weekday().num_days_from_monday() as usize);
    let day = match lang() {
        Lang::Vi => format!("{} {}", weekday.map_or("chủ nhật".into(), |name| format!("thứ {name}")), start.format("%-d/%-m/%Y")),
        Lang::En => start.format("%A %-d %b %Y").to_string(),
    };
    match Unit::of(range) {
        Some(Unit::Month) => start.format(tr!("Tháng %-m/%Y", "%B %Y")).to_string(),
        Some(Unit::Day) => format::capitalized(&day),
        _ if Unit::Day.around(range.start).end >= range.end => {
            // Hết ngày thì viết 24:00, chứ 00:00 trông như đầu ngày.
            let end = if end.date_naive() == start.date_naive() { end.format("%H:%M").to_string() } else { "24:00".into() };
            format!("{} – {end}, {day}", start.format("%H:%M"))
        }
        _ => format!("{} – {}", format::exact(range.start), format::exact(range.end)),
    }
}

/// Tên khoảng để đặt tên tệp: xếp theo tên cũng là xếp theo thời gian.
pub fn file_name(range: &Range<Millis>) -> String {
    let (start, end) = (format::local(range.start), format::local(range.end));
    let pattern = match Unit::of(range) {
        Some(Unit::Month) => "%Y-%m",
        Some(Unit::Day) => "%Y-%m-%d",
        Some(Unit::Hour) => "%Y-%m-%d %Hh",
        None => {
            let end = end.format(if start.date_naive() == end.date_naive() { "%Hh%M" } else { "%Y-%m-%d %Hh%M" });
            return trf!("{} đến {end}", "{} to {end}", start.format("%Y-%m-%d %Hh%M"));
        }
    };
    start.format(pattern).to_string()
}

/// Một lần mất kết nối, đã cắt theo hai đầu của báo cáo.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Outage {
    pub span: Range<Millis>,
    pub ending: Ending,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Ending {
    /// Đã có lại, hoặc còn kéo dài sang sau khoảng báo cáo.
    Known,
    /// Tới lúc lập báo cáo vẫn chưa có lại.
    Ongoing,
    /// Ngừng theo dõi lúc chưa có lại, nên thật ra còn kéo dài hơn.
    Unknown,
}

/// Các lần mất kết nối có dính tới `range`, cũ trước. Lần chưa hết thì tính tới `now`. Hai đầu bỏ phần lẻ của giây, để
/// giờ ghi ra và thời gian kéo dài luôn khớp nhau.
pub fn outages(events: &[EventRow], range: &Range<Millis>, now: Millis) -> Vec<Outage> {
    let inside = |event: &EventRow| {
        let last = event.last.unwrap_or(now);
        let ending = match event.last {
            _ if last > range.end => Ending::Known,
            None => Ending::Ongoing,
            Some(_) if event.cut => Ending::Unknown,
            Some(_) => Ending::Known,
        };
        let whole = |at: Millis| at.div_euclid(SECOND) * SECOND;
        let span = whole(event.first.max(range.start))..whole(last.min(range.end));
        (span.start < span.end).then_some(Outage { span, ending })
    };
    events.iter().filter(|event| event.topic == Topic::Ping).filter_map(inside).collect()
}

pub fn total(outages: &[Outage]) -> Millis {
    outages.iter().map(|outage| outage.span.end - outage.span.start).sum()
}

/// Nhiều quá thì chỉ giữ `most` lần dài nhất, vẫn theo thứ tự thời gian.
pub fn longest(outages: &[Outage], most: usize) -> Vec<&Outage> {
    let mut kept: Vec<&Outage> = outages.iter().collect();
    kept.sort_by_key(|outage| outage.span.start - outage.span.end);
    kept.truncate(most);
    kept.sort_by_key(|outage| outage.span.start);
    kept
}

#[cfg(test)]
pub(crate) mod testing {
    use super::*;
    use crate::format::MINUTE;
    use crate::route::testing::{DEST, round, route};
    use crate::store::Store;
    use std::sync::Arc;

    /// Đầu một phút.
    pub const START: Millis = 1_700_000_040_000;

    /// Ba phút đo, 10 giây một vòng, cứ hai vòng thì mất một từ hop 2 trở đi. Đường `1 2 D` đổi thành `1 7 D` ở phút cuối.
    pub fn measured() -> (tempfile::TempDir, Store, Source) {
        let dir = tempfile::tempdir().unwrap();
        let mut store = Store::open(&dir.path().join("history.db")).unwrap();
        let id = store.add_target("a.vn", DEST, 10_000).unwrap();
        let change = START + 2 * MINUTE;
        let text = |at: Millis| match (at < change, (at - START) % 20_000 == 0) {
            (true, true) => "1 2 D",
            (false, true) => "1 7 D",
            (_, false) => "1 * * *",
        };
        let batch: Vec<_> = (START..START + 3 * MINUTE).step_by(10_000).map(|at| (id, Arc::new(round(at, text(at))))).collect();
        store.add_rounds(&batch).unwrap();
        store.add_route(id, START, change - 10_000, true, &route("1 2 D")).unwrap();
        store.add_route(id, change, change + 50_000, false, &route("1 7 D")).unwrap();
        let source = Source {
            row: store.targets().unwrap().remove(0),
            routes: store.routes(id).unwrap(),
            rules: Rules::default(),
            names: HashMap::new(),
            graphs: vec![None],
            shows_changes: true,
        };
        (dir, store, source)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::format::MINUTE;
    use chrono::{Local, TimeZone};

    fn at(year: i32, month: u32, day: u32, hour: u32, minute: u32) -> Millis {
        Local.with_ymd_and_hms(year, month, day, hour, minute, 0).unwrap().timestamp_millis()
    }

    #[test]
    fn calendar_units_follow_local_midnight() {
        let noon = at(2026, 12, 26, 12, 34);
        assert_eq!(Unit::Hour.around(noon), at(2026, 12, 26, 12, 0)..at(2026, 12, 26, 13, 0));
        let day = at(2026, 12, 26, 0, 0)..at(2026, 12, 27, 0, 0);
        assert_eq!(
            [Unit::Day.around(noon), Unit::Day.around(day.start), Unit::Day.around(day.end - 1)],
            [day.clone(), day.clone(), day.clone()]
        );
        assert_eq!(Unit::Day.step(&day, true), at(2026, 12, 27, 0, 0)..at(2026, 12, 28, 0, 0));
        assert_eq!(Unit::Day.step(&day, false), at(2026, 12, 25, 0, 0)..at(2026, 12, 26, 0, 0));
        assert_eq!(Unit::Hour.step(&Unit::Hour.around(day.start), false).start, at(2026, 12, 25, 23, 0));
    }

    #[test]
    fn months_have_their_own_length() {
        let december = Unit::Month.around(at(2027, 12, 31, 23, 59));
        assert_eq!(december, at(2027, 12, 1, 0, 0)..at(2028, 1, 1, 0, 0));
        let january = Unit::Month.step(&december, true);
        let february = Unit::Month.step(&january, true);
        assert_eq!((january.start, february), (december.end, at(2028, 2, 1, 0, 0)..at(2028, 3, 1, 0, 0)));
        assert_eq!(Unit::Month.step(&january, false), december);
    }

    #[test]
    fn ranges_are_called_what_people_call_them() {
        let names = |range: Range<Millis>| (title(&range), file_name(&range));
        let told = |title: &str, file: &str| (title.to_owned(), file.to_owned());
        let noon = at(2026, 12, 26, 12, 0);
        assert_eq!(names(Unit::Month.around(noon)), told("Tháng 12/2026", "2026-12"));
        assert_eq!(names(Unit::Day.around(noon)), told("Thứ Bảy 26/12/2026", "2026-12-26"));
        assert_eq!(names(Unit::Day.around(noon + 24 * HOUR)).0, "Chủ nhật 27/12/2026");
        assert_eq!(names(Unit::Hour.around(noon)), told("12:00 – 13:00, thứ Bảy 26/12/2026", "2026-12-26 12h"));
        assert_eq!(names(noon + 5 * MINUTE..noon + 12 * HOUR).0, "12:05 – 24:00, thứ Bảy 26/12/2026");
        assert_eq!(names(noon..noon + 90 * MINUTE), told("12:00 – 13:30, thứ Bảy 26/12/2026", "2026-12-26 12h00 đến 13h30"));
        let odd = noon - 28 * HOUR..noon + 30 * MINUTE;
        assert_eq!(names(odd), told("25/12/2026 08:00 – 26/12/2026 12:30", "2026-12-25 08h00 đến 2026-12-26 12h30"));
    }

    #[test]
    fn outage_totals_are_cut_to_the_range() {
        // Tính bằng giây, mỗi sự việc bắt đầu trễ hơn 0,9 giây và kết thúc trễ hơn 0,1 giây.
        let event = |topic, first: Millis, last: Option<Millis>, cut| {
            let (first, last) = (first * 1000 + 900, last.map(|last| last * 1000 + 100));
            EventRow { id: 0, target: 1, topic, first, last, cut, detail: String::new() }
        };
        let ping = |first, last| event(Topic::Ping, first, last, false);
        let events = [
            ping(0, Some(90)),
            ping(50, Some(150)),
            event(Topic::Route, 180, Some(190), false),
            event(Topic::Ping, 200, Some(260), true),
            event(Topic::Ping, 280, Some(900), true),
            ping(300, None),
            ping(420, None),
        ];
        let found = outages(&events, &(100_000..400_000), 350_500);
        let outage = |span: Range<Millis>, ending| Outage { span: span.start * 1000..span.end * 1000, ending };
        let expected = [
            outage(100..150, Ending::Known),
            outage(200..260, Ending::Unknown),
            outage(280..400, Ending::Known),
            outage(300..350, Ending::Ongoing),
        ];
        assert_eq!(found, expected);
        assert_eq!(total(&found), (50 + 60 + 120 + 50) * 1000);
        assert_eq!(longest(&found, 2), [&found[1], &found[2]]);
        assert_eq!(longest(&found, 9).len(), 4);
    }
}
