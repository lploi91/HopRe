//! Khoảng thời gian đang xem, và hàng nút để chọn nó.

use super::targets;
use super::theme::outlined;
use crate::format::{self, DAY, Edge, HOUR, MINUTE, SECOND, moment};
use crate::history::Window;
use crate::model::Millis;
use crate::monitor::KEEP_MINUTES;
use crate::store::RouteRow;
use crate::{tr, trf};
use egui::{Button, Grid, Key, Label, Popup, PopupCloseBehavior, RichText, Role, TextEdit, Ui, WidgetInfo};
use std::ops::Range;

/// Một độ dài có sẵn để bấm.
pub struct Usual {
    /// Tiếng Việt và tiếng Anh.
    names: [&'static str; 2],
    pub ms: Millis,
    /// Độ dài chia hết cho số đoạn, nên các đoạn cũ không đổi khi thời gian trôi.
    pub buckets: usize,
}

impl Usual {
    pub fn name(&self) -> &'static str {
        tr!(self.names[0], self.names[1])
    }
}

pub const LENGTHS: [Usual; 6] = [
    // Đoạn nửa giây, ngắn hơn mọi nhịp đo, nên mỗi vòng đo là một điểm riêng.
    Usual { names: ["10 phút", "10 min"], ms: 10 * MINUTE, buckets: 1200 },
    Usual { names: ["1 giờ", "1 hour"], ms: HOUR, buckets: 720 },
    Usual { names: ["6 giờ", "6 hours"], ms: 6 * HOUR, buckets: 720 },
    Usual { names: ["24 giờ", "24 hours"], ms: DAY, buckets: 720 },
    Usual { names: ["7 ngày", "7 days"], ms: 7 * DAY, buckets: 720 },
    Usual { names: ["30 ngày", "30 days"], ms: 30 * DAY, buckets: 720 },
];

/// Đồ thị trên cửa sổ có nhiều nhất chừng này đoạn, khi người dùng tự chọn hai đầu.
const MOST_BUCKETS: usize = 720;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Length {
    /// Chỉ số trong [`LENGTHS`].
    Usual(usize),
    /// Dài đúng chừng này, do người dùng tự chọn hai đầu.
    Own(Millis),
}

impl Length {
    pub fn ms(self) -> Millis {
        match self {
            Self::Usual(index) => LENGTHS[index].ms,
            Self::Own(ms) => ms,
        }
    }

    /// Mỗi đoạn vẽ dài chừng này.
    fn step(self) -> Millis {
        match self {
            Self::Usual(index) => LENGTHS[index].ms / LENGTHS[index].buckets as Millis,
            Self::Own(ms) => round_step(ms, MOST_BUCKETS),
        }
    }
}

/// Bước tròn ngắn nhất để chia một khoảng dài `ms` thành nhiều nhất `most` đoạn. Bước dài hơn một phút thì
/// chứa trọn số phút, vì số liệu cũ chỉ còn theo phút.
pub fn round_step(ms: Millis, most: usize) -> Millis {
    const SECONDS: [Millis; 6] = [1, 2, 5, 10, 15, 30];
    const MINUTES: [Millis; 13] = [1, 2, 5, 10, 15, 30, 60, 120, 180, 360, 720, 1440, 2880];
    let steps = SECONDS.map(|seconds| seconds * SECOND).into_iter().chain(MINUTES.map(|minutes| minutes * MINUTE));
    steps.into_iter().find(|step| ms <= step * most as Millis).unwrap_or(2 * DAY)
}

/// Khoảng thời gian đang xem.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Period {
    pub length: Length,
    /// `None` là luôn theo hiện tại.
    pub end: Option<Millis>,
}

impl Period {
    /// Theo hiện tại, dài bằng độ dài có sẵn thứ `index`.
    pub const fn latest(index: usize) -> Self {
        Self { length: Length::Usual(index), end: None }
    }

    pub fn between(range: &Range<Millis>) -> Self {
        Self { length: Length::Own(range.end - range.start), end: Some(range.end) }
    }

    pub fn range(&self, now: Millis) -> Range<Millis> {
        let end = self.end.unwrap_or_else(|| self.end_covering(now));
        end - self.length.ms()..end
    }

    /// Đầu đoạn gần nhất sau `at`.
    fn end_covering(&self, at: Millis) -> Millis {
        let step = self.length.step();
        (at.div_euclid(step) + 1) * step
    }

    /// Lùi hoặc tiến nửa khoảng. Chạm tới hiện tại thì lại đi theo hiện tại.
    pub fn shift(&mut self, forward: bool, now: Millis) {
        let half = self.half();
        self.end_at(self.range(now).end + if forward { half } else { -half }, now);
    }

    /// Nửa khoảng, tròn phút nếu đủ dài.
    fn half(&self) -> Millis {
        let half = self.length.ms() / 2;
        if half > MINUTE { half / MINUTE * MINUTE } else { half }
    }

    fn end_at(&mut self, end: Millis, now: Millis) {
        self.end = (end < self.end_covering(now)).then_some(end);
    }

    /// Dời tới chỗ thấy được `at`, nếu đang không thấy.
    pub fn reveal(&mut self, at: Millis, now: Millis) {
        if !self.range(now).contains(&at) {
            self.end_at(self.end_covering(at + self.half()), now);
        }
    }

    pub fn window(&self, target: i64, route: Option<&RouteRow>, now: Millis) -> Window {
        let Range { start, end } = self.range(now);
        let stats_from = route.map_or(start, |route| route.first.max(start));
        Window { stats_from, ..in_steps(target, &(start..end), self.length.step()) }
    }
}

/// Chia khoảng này thành các đoạn tròn, nhiều nhất `most` đoạn.
pub fn split(target: i64, range: &Range<Millis>, most: usize) -> Window {
    in_steps(target, range, round_step(range.end - range.start, most))
}

/// Khoảng tự chọn có thể không chia hết, khi đó đoạn cuối lấn qua một chút.
fn in_steps(target: i64, range: &Range<Millis>, step: Millis) -> Window {
    let buckets = ((range.end - range.start + step - 1) / step) as usize;
    Window { target, from: range.start, to: range.start + step * buckets as Millis, buckets, stats_from: range.start }
}

/// Hai đầu của một khoảng, dạng chữ đang gõ.
#[derive(Clone, Debug, Default)]
pub struct Draft {
    from: String,
    to: String,
    problem: Option<String>,
}

impl Draft {
    pub fn of(range: &Range<Millis>) -> Self {
        Self { from: format::exact(range.start), to: format::exact(range.end), problem: None }
    }

    /// Khoảng đã gõ, hoặc vì sao chưa dùng được.
    fn read(&self, now: Millis) -> Result<Range<Millis>, String> {
        let read = |text: &str, edge| {
            let unclear = || {
                trf!(
                    "Chưa hiểu “{}”. Viết như 26/12/2026 08:00, 26/12 hoặc 8h30.",
                    "“{}” was not understood. Write it like 26 Dec 2026 08:00, 26 Dec or 8:30.",
                    text.trim()
                )
            };
            format::parse_moment(text, now, edge).ok_or_else(unclear)
        };
        let range = read(&self.from, Edge::Start)?..read(&self.to, Edge::End)?;
        if range.start >= range.end {
            Err(tr!("Lúc bắt đầu phải trước lúc kết thúc.", "The start must be before the end.").into())
        } else if range.start >= now {
            Err(tr!("Khoảng này chưa tới, nên chưa có số đo.", "This period is in the future, so there are no measurements yet.").into())
        } else if range.end - range.start > KEEP_MINUTES {
            Err(tr!(
                "Khoảng dài nhất là 13 tháng, vì số liệu cũ hơn đã bị xoá.",
                "The longest period is 13 months, because older data has been deleted."
            )
            .into())
        } else {
            Ok(range)
        }
    }

    /// Hai ô gõ và lời báo nếu gõ sai. Trả về khoảng mới khi người dùng bấm nút hoặc nhấn Enter.
    pub fn show(&mut self, ui: &mut Ui, action: &str, now: Millis) -> Option<Range<Millis>> {
        let mut entered = false;
        Grid::new("hai đầu khoảng thời gian").num_columns(2).show(ui, |ui| {
            for (name, text) in [(tr!("Từ", "From"), &mut self.from), (tr!("Đến", "To"), &mut self.to)] {
                ui.label(name);
                let field = outlined(ui, |ui| ui.add(TextEdit::singleline(text).desired_width(170.0)));
                field.widget_info(|| WidgetInfo::labeled(Role::TextInput, true, trf!("{name} lúc", "{name} time")));
                if field.changed() {
                    self.problem = None;
                }
                entered |= field.lost_focus() && ui.input(|input| input.key_pressed(Key::Enter));
                ui.end_row();
            }
        });
        if let Some(problem) = &self.problem {
            targets::problem(ui, problem);
        } else {
            ui.label(RichText::new(tr!("Chỉ gõ ngày thì tính trọn ngày đó", "A date alone means the whole day")).small().weak());
        }
        if !(ui.button(action).clicked() || entered) {
            return None;
        }
        self.read(now).map_err(|problem| self.problem = Some(problem)).ok()
    }
}

/// Các nút chọn khoảng, đặt trong một hàng ngang của nơi gọi.
pub fn bar(ui: &mut Ui, period: &mut Period, draft: &mut Draft, now: Millis) {
    for (index, length) in LENGTHS.iter().enumerate() {
        ui.selectable_value(&mut period.length, Length::Usual(index), length.name());
    }
    let own = ui.selectable_label(matches!(period.length, Length::Own(_)), tr!("Tuỳ chọn", "Custom"));
    if own.clicked() {
        *draft = Draft::of(&period.range(now));
    }
    Popup::from_toggle_button_response(&own).close_behavior(PopupCloseBehavior::CloseOnClickOutside).show(|ui| {
        ui.set_max_width(270.0);
        if let Some(range) = draft.show(ui, tr!("Xem khoảng này", "View this period"), now) {
            *period = Period::between(&range);
            ui.close();
        }
    });
    ui.add_space(8.0);
    if ui.button("‹").on_hover_text(tr!("Xem sớm hơn", "Earlier")).clicked() {
        period.shift(false, now);
    }
    if ui.add_enabled(period.end.is_some(), Button::new("›")).on_hover_text(tr!("Xem muộn hơn", "Later")).clicked() {
        period.shift(true, now);
    }
    let range = period.range(now);
    if period.end.is_some() {
        ui.add(Label::new(format!("{} – {}", moment(range.start, now), moment(range.end, now))).extend());
        if ui.button(tr!("Về hiện tại", "Back to now")).clicked() {
            period.end = None;
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::route::testing::route;

    const NOW: Millis = 1_800_000_000_123;

    #[test]
    fn live_range_moves_in_whole_buckets() {
        let period = Period::latest(1);
        let range = period.range(NOW);
        assert_eq!(range.end - range.start, HOUR);
        assert!(range.contains(&NOW) && range.end - NOW <= 5_000);
        assert_eq!(period.range(NOW + 4_000), range, "chưa hết đoạn thì hình đứng yên");
        assert_eq!(period.range(NOW + 5_000).start, range.start + 5_000);
    }

    #[test]
    fn every_length_splits_evenly() {
        for length in &LENGTHS {
            assert_eq!(length.ms % length.buckets as Millis, 0, "{}", length.name());
            let step = length.ms / length.buckets as Millis;
            assert!(step < MINUTE || step % MINUTE == 0, "{}: đoạn phải chứa trọn số phút", length.name());
        }
    }

    #[test]
    fn stepping_back_and_forth() {
        let mut period = Period::latest(1);
        let live = period.range(NOW);
        period.shift(false, NOW);
        assert_eq!(period.range(NOW).start, live.start - HOUR / 2);
        assert_eq!(period.range(NOW + HOUR), period.range(NOW), "xem quá khứ thì không trôi theo hiện tại");
        period.shift(false, NOW);
        period.shift(true, NOW);
        assert_eq!(period.range(NOW).start, live.start - HOUR / 2);
        period.shift(true, NOW);
        assert_eq!(period.end, None);
        period.shift(true, NOW);
        assert_eq!(period.end, None, "không xem được tương lai");
    }

    #[test]
    fn revealing_a_moment_moves_only_when_needed() {
        let mut period = Period::latest(1);
        period.reveal(NOW - 10 * MINUTE, NOW);
        assert_eq!(period.end, None);
        let old = NOW - 3 * DAY;
        period.reveal(old, NOW);
        let range = period.range(NOW);
        assert!((range.start + 25 * MINUTE..range.end - 25 * MINUTE).contains(&old), "nằm gần giữa để thấy cả trước lẫn sau");
        period.reveal(old + 10 * MINUTE, NOW);
        assert_eq!(period.range(NOW), range);
    }

    #[test]
    fn statistics_start_with_the_route_in_use() {
        let row = |first| RouteRow { id: 2, first, last: first + 1, baseline: false, route: route("1 D") };
        let period = Period::latest(0);
        let window = |first| period.window(7, Some(&row(first)), NOW);
        assert_eq!(window(NOW - MINUTE).stats_from, NOW - MINUTE);
        assert_eq!(window(NOW - DAY).stats_from, window(0).from);
        assert_eq!((window(0).target, window(0).buckets), (7, 1200));
        assert_eq!(window(0).to, period.range(NOW).end);
    }

    #[test]
    fn own_range_is_shown_exactly() {
        let range = NOW - 5 * DAY..NOW - 5 * DAY + 25 * HOUR + MINUTE;
        let period = Period::between(&range);
        assert_eq!(period.range(NOW), range);
        let window = period.window(7, None, NOW);
        assert_eq!((window.from, window.stats_from), (range.start, range.start));
        let step = (window.to - window.from) / window.buckets as Millis;
        assert_eq!((window.to - window.from) % window.buckets as Millis, 0);
        assert_eq!((step, window.to - range.end), (5 * MINUTE, 4 * MINUTE), "lấn qua chưa tới một đoạn");
    }

    #[test]
    fn steps_of_an_own_range_are_round() {
        let step = |ms| round_step(ms, 720);
        assert_eq!([5 * MINUTE, 12 * MINUTE, 7 * HOUR, DAY, 31 * DAY].map(step), [SECOND, SECOND, MINUTE, 2 * MINUTE, 2 * HOUR]);
        for ms in (1..400).map(|days| days * DAY).chain((1..600).map(|minutes| minutes * MINUTE + 1)) {
            let step = step(ms);
            assert!(ms <= step * 720, "{ms}");
            assert!(step < MINUTE || step % MINUTE == 0);
        }
    }

    #[test]
    fn own_range_moves_like_the_others() {
        let mut period = Period::between(&(NOW - 5 * HOUR..NOW - 2 * HOUR));
        period.shift(false, NOW);
        assert_eq!(period.range(NOW), NOW - 6 * HOUR - 30 * MINUTE..NOW - 3 * HOUR - 30 * MINUTE);
        (0..3).for_each(|_| period.shift(true, NOW));
        assert_eq!(period.end, None, "tới hiện tại thì đi theo hiện tại");
        assert!(period.range(NOW).contains(&NOW));
        assert_eq!(period.length, Length::Own(3 * HOUR));
        let mut short = Period::between(&(NOW - HOUR..NOW - 55 * MINUTE));
        short.shift(true, NOW);
        assert_eq!(short.end, Some(NOW - 53 * MINUTE), "nửa của 5 phút, làm tròn phút");
    }

    #[test]
    fn typed_range_is_checked() {
        let now = format::parse_moment("26/12/2026 15:00", 0, Edge::Start).unwrap();
        let read = |from: &str, to: &str| Draft { from: from.into(), to: to.into(), problem: None }.read(now);
        let day = format::parse_moment("25/12/2026", now, Edge::Start).unwrap();
        assert_eq!(read("25/12", "25/12"), Ok(day..day + DAY));
        assert_eq!(read("25/12/2026 08:00", "8h30"), Ok(day + 8 * HOUR..day + DAY + 8 * HOUR + 30 * MINUTE));
        let reason = |from, to| read(from, to).unwrap_err();
        assert!(reason("rác", "25/12").contains("“rác”"));
        assert!(reason("25/12", "24/12 08:00").contains("phải trước"));
        assert!(reason("27/12", "28/12").contains("chưa tới"));
        assert!(reason("1/1/2020", "25/12").contains("13 tháng"));
        assert_eq!(read("25/12", "31/12").unwrap().end, day + 7 * DAY, "phần cuối ở tương lai thì để trống, không báo sai");
        let again = Draft::of(&(day..day + DAY));
        assert_eq!(again.read(now), Ok(day..day + DAY), "mở lại hai ô thì đúng khoảng đang xem");
    }
}
