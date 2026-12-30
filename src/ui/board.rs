//! Trang so sánh: từ 2 tới 5 đồ thị của các đích khác nhau, chung trục giờ và chung thang độ trễ.

use super::export::Request;
use super::graph::{self, Subject};
use super::period::{self, Draft, LENGTHS, Length, Period};
use super::sheet::Wanted;
use super::theme::palette;
use super::timeline::{self, Event, Stamp, Strip, Timeline};
use super::view::{self, Source};
use crate::format::{self, capitalized};
use crate::health::standing;
use crate::history::{History, Window};
use crate::model::Millis;
use crate::monitor::{Monitor, State, Target};
use crate::route::Route;
use crate::stats::Bucket;
use crate::{tr, trf};
use egui::{Align, Button, CentralPanel, Frame, Label, Layout, Margin, RichText, Role, Sense, Ui, WidgetInfo, vec2};
use std::ops::{Range, RangeInclusive};

const COUNTS: RangeInclusive<usize> = 2..=5;
const MOST: usize = *COUNTS.end();

/// Tên của phần cần nhớ trong bảng lựa chọn.
pub const SETTING: &str = "so sánh";

/// Một đồ thị trên trang.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
struct Panel {
    target: Option<i64>,
    subject: Subject,
    shows_changes: bool,
}

impl Panel {
    const EMPTY: Self = Self { target: None, subject: Subject::Destination, shows_changes: true };
}

/// Người dùng vừa làm gì trên trang.
pub enum Act {
    /// Bấm vào lần đổi đường có mã này.
    OpenChange(i64),
    Export(Request),
}

pub struct Board {
    /// 0 là chưa mở trang này lần nào, nên chưa biết nên có mấy đồ thị.
    count: usize,
    /// Các ô ngoài `count` vẫn nhớ lựa chọn cũ, để tăng số đồ thị lên lại thì có ngay.
    panels: [Panel; MOST],
    period: Period,
    draft: Draft,
    /// Bản đã nhờ ghi lại lần gần nhất.
    remembered: String,
}

impl Board {
    /// `remembered` là thứ lần mở trước đã ghi lại.
    pub fn open(remembered: Option<&String>) -> Self {
        let fresh = || Self {
            count: 0,
            panels: [Panel::EMPTY; MOST],
            period: Period::latest(1),
            draft: Draft::default(),
            remembered: String::new(),
        };
        remembered.and_then(|text| Self::decode(text)).unwrap_or_else(fresh)
    }

    /// Số đồ thị, độ dài khoảng xem, rồi tới từng ô: `3 1 12:d:1 15:3:0 -:d:1 …`.
    fn encode(&self) -> String {
        let length = match self.period.length {
            Length::Usual(index) => index.to_string(),
            Length::Own(ms) => format!("={ms}"),
        };
        let mut text = format!("{} {length}", self.count);
        for panel in &self.panels {
            let target = panel.target.map_or("-".into(), |id| id.to_string());
            let subject = match panel.subject {
                Subject::Hop(index) => index.to_string(),
                Subject::Destination => "d".into(),
            };
            text += &format!(" {target}:{subject}:{}", u8::from(panel.shows_changes));
        }
        text
    }

    fn decode(text: &str) -> Option<Self> {
        let mut words = text.split(' ');
        let count = words.next()?.parse().ok().filter(|count| COUNTS.contains(count))?;
        let length = words.next()?;
        let length = match length.strip_prefix('=') {
            Some(ms) => Length::Own(ms.parse().ok().filter(|ms| (1..=crate::monitor::KEEP_MINUTES).contains(ms))?),
            None => Length::Usual(length.parse().ok().filter(|index| *index < LENGTHS.len())?),
        };
        let panel = |word: &str| {
            let [target, subject, shows] = word.split(':').collect::<Vec<_>>().try_into().ok()?;
            Some(Panel {
                target: if target == "-" { None } else { Some(target.parse().ok()?) },
                subject: if subject == "d" { Subject::Destination } else { Subject::Hop(subject.parse().ok()?) },
                shows_changes: shows == "1",
            })
        };
        let panels = words.map(panel).collect::<Option<Vec<_>>>()?.try_into().ok()?;
        Some(Self { count, panels, period: Period { length, end: None }, draft: Draft::default(), remembered: text.to_owned() })
    }

    /// Ô nào có đích đã bị xoá thì thành ô trống, và ô trống nhận đích đầu danh sách chưa có đồ thị.
    fn settle(&mut self, targets: &[i64]) {
        if self.count == 0 {
            self.count = targets.len().clamp(*COUNTS.start(), MOST);
        }
        for panel in &mut self.panels {
            if panel.target.is_some_and(|id| !targets.contains(&id)) {
                *panel = Panel::EMPTY;
            }
        }
        let shown = &mut self.panels[..self.count];
        for index in 0..shown.len() {
            if shown[index].target.is_none() {
                shown[index].target = targets.iter().copied().find(|id| shown.iter().all(|panel| panel.target != Some(*id)));
            }
        }
    }

    pub fn show(&mut self, ui: &mut Ui, monitor: &Monitor, history: &mut History, state: &State, now: Millis) -> Option<Act> {
        self.settle(&state.targets.iter().map(|target| target.row.id).collect::<Vec<_>>());
        let body = Frame::new().fill(palette(ui).surface).inner_margin(Margin::symmetric(16, 12));
        let mut exports = false;
        let event = CentralPanel::default().frame(body).show(ui, |ui| {
            exports = self.header(ui);
            ui.horizontal_wrapped(|ui| period::bar(ui, &mut self.period, &mut self.draft, now));
            ui.add_space(4.0);
            self.graphs(ui, history, state, now)
        });
        let encoded = self.encode();
        if encoded != self.remembered {
            monitor.remember(SETTING, encoded.clone());
            self.remembered = encoded;
        }
        if exports {
            let shown = self.panels[..self.count].iter();
            let wanted = |panel: &Panel| Some(Wanted { target: panel.target?, subject: panel.subject, shows_changes: panel.shows_changes });
            return Some(Act::Export(Request { graphs: shown.filter_map(wanted).collect(), range: self.period.range(now) }));
        }
        match event.inner {
            Some(Event::OpenChange(id)) => Some(Act::OpenChange(id)),
            _ => None,
        }
    }

    /// Trả về `true` khi nút xuất hình được bấm.
    fn header(&mut self, ui: &mut Ui) -> bool {
        ui.horizontal(|ui| {
            ui.heading(tr!("So sánh đồ thị", "Compare graphs"));
            ui.add_space(12.0);
            ui.label(tr!("Số đồ thị", "Graphs"));
            ui.spacing_mut().item_spacing.x = 2.0;
            for count in COUNTS {
                let button = ui.selectable_value(&mut self.count, count, count.to_string());
                button.widget_info(|| {
                    WidgetInfo::selected(Role::RadioButton, true, self.count == count, trf!("{count} đồ thị", "{count} graphs"))
                });
            }
            let some = self.panels[..self.count].iter().any(|panel| panel.target.is_some());
            let button = |ui: &mut Ui| ui.add_enabled(some, Button::new(tr!("Xuất báo cáo", "Export report"))).clicked();
            ui.with_layout(Layout::right_to_left(Align::Center), button).inner
        })
        .inner
    }

    fn graphs(&mut self, ui: &mut Ui, history: &mut History, state: &State, now: Millis) -> Option<Event> {
        // Vừa bấm đổi số đồ thị thì các ô mới cần được nhận đích ngay trong lần vẽ này.
        self.settle(&state.targets.iter().map(|target| target.row.id).collect::<Vec<_>>());
        let range = self.period.range(now);
        let found: Vec<Option<(&Target, Option<&Route>, Window)>> = self.panels[..self.count]
            .iter()
            .map(|panel| {
                let target = state.target(panel.target?)?;
                let route = view::route_at(&target.routes, range.end - 1).map(|row| &row.route);
                // Trang này không có bảng hop, nên số liệu tính cả khoảng chứ không chỉ từ lần đổi đường gần nhất.
                Some((target, route, self.period.window(target.row.id, None, now)))
            })
            .collect();
        for (_, _, window) in found.iter().flatten() {
            view::ask(*window, now, history);
        }
        let shown: Vec<Shown> = found.into_iter().map(|found| Shown::read(found, now, history)).collect();

        let strips = shown.iter().zip(&self.panels).enumerate().map(|(index, (shown, panel))| shown.strip(index, panel, &range)).collect();
        let timeline = Timeline { range, strips, stamp: Stamp::Relative, same_target: false, picked: None, marks: None };
        let panels = &mut self.panels;
        timeline::show(ui, &timeline, now, |ui, index| title(ui, &mut panels[index], &shown[index], &timeline.strips[index], state, now))
    }
}

/// Những gì đọc được cho một ô.
struct Shown<'a> {
    target: Option<&'a Target>,
    route: Option<&'a Route>,
    span: Option<Result<Source<'a>, &'a str>>,
}

impl<'a> Shown<'a> {
    fn read(found: Option<(&'a Target, Option<&'a Route>, Window)>, now: Millis, history: &'a History) -> Self {
        let Some((target, route, window)) = found else { return Self { target: None, route: None, span: None } };
        Self { target: Some(target), route, span: view::span(target, window, now, history) }
    }

    fn strip(&self, index: usize, panel: &Panel, range: &Range<Millis>) -> Strip<'_> {
        let subject = self.route.map_or(tr!("đích", "target").into(), |route| panel.subject.name(route));
        let blank = Window { target: 0, from: range.start, to: range.end, buckets: 1, stats_from: range.start };
        let (window, buckets, coarsest) = match &self.span {
            Some(Ok(span)) => (span.window, panel.subject.buckets(&span.series), span.coarsest),
            _ => (blank, &[][..], 0),
        };
        Strip {
            key: index,
            name: self.target.map_or(tr!("trống", "empty").into(), |target| format!("{}, {subject}", target.row.name())),
            window,
            buckets,
            interval: self.target.map_or(1000, |target| Millis::from(target.row.interval_ms)).max(coarsest),
            changes: self.target.map_or(Vec::new(), |target| graph::changes(&target.routes, range)),
            shows_changes: panel.shows_changes,
        }
    }
}

/// Tiêu đề của một đồ thị: chọn đích, chọn hop, số liệu của cả khoảng.
fn title(ui: &mut Ui, panel: &mut Panel, shown: &Shown, strip: &Strip, state: &State, now: Millis) {
    let ordinal = strip.key + 1;
    let switch = |ui: &mut Ui| {
        if shown.target.is_some() {
            graph::changes_switch(ui, &trf!("đồ thị {ordinal}", "graph {ordinal}"), &mut panel.shows_changes);
        }
    };
    let mut chosen = None;
    graph::title(ui, switch, |ui| {
        ui.spacing_mut().item_spacing.x = 4.0;
        if let Some(target) = shown.target {
            let (health, status) = standing(target, now);
            let (spot, response) = ui.allocate_exact_size(vec2(14.0, 20.0), Sense::hover());
            health.paint(ui.painter(), spot.center(), palette(ui));
            response.on_hover_text(status);
        }
        let host = shown.target.map_or(tr!("Chọn đích…", "Choose a target…").into(), |target| target.row.name());
        let picked = graph::menu(ui, &host, &trf!("Đồ thị {ordinal} vẽ đích: {host}", "Graph {ordinal} target: {host}"), |ui| {
            let mut picked = None;
            for target in &state.targets {
                let row = &target.row;
                let addr = if row.name() == row.addr.to_string() { String::new() } else { row.addr.to_string() };
                if graph::choice(ui, &row.name(), &addr, panel.target == Some(row.id), true) {
                    picked = Some(row.id);
                }
            }
            picked
        });
        chosen = picked.flatten().filter(|id| panel.target != Some(*id));
        let Some((_, route)) = shown.target.zip(shown.route) else {
            return graph::note(
                ui,
                if shown.target.is_some() {
                    tr!("Đích này chưa có số đo", "This target has no measurements yet")
                } else {
                    tr!("Thêm đích ở cột bên trái, rồi chọn ở đây", "Add a target in the left column, then choose it here")
                },
            );
        };
        let hop = capitalized(&panel.subject.name(route));
        let list = |ui: &mut Ui| graph::hops(ui, route, &state.names, panel.subject, |_| false);
        if let Some(subject) = graph::menu(ui, &hop, &trf!("Đồ thị {ordinal} vẽ hop: {hop}", "Graph {ordinal} hop: {hop}"), list).flatten()
        {
            panel.subject = subject;
        }
        match &shown.span {
            Some(Ok(_)) => summary(ui, strip.buckets),
            Some(Err(error)) => graph::note(ui, &trf!("Không đọc được lịch sử: {error}", "Cannot read the history: {error}")),
            None => graph::note(ui, tr!("Đang đọc lịch sử…", "Reading the history…")),
        }
    });
    if let Some(id) = chosen {
        *panel = Panel { target: Some(id), subject: Subject::Destination, ..*panel };
    }
}

/// Số liệu của cả đoạn đồ thị đang thấy.
fn summary(ui: &mut Ui, buckets: &[Bucket]) {
    let total = Bucket::total(buckets);
    if total.sent == 0 {
        return graph::note(ui, tr!("Chưa có số đo trong khoảng này", "No measurements in this period yet"));
    }
    let loss = format::percent(total.lost as f32 / total.sent as f32);
    let Some(average) = total.avg_us() else {
        return graph::note(ui, &trf!("Không trả lời lần nào trong {} lần đo", "No reply in {} probes", format::count(total.sent)));
    };
    let text = trf!("Trung bình {} ms, mất gói {loss}", "Average {} ms, packet loss {loss}", format::ms(average));
    let (least, most, times) = (format::ms(total.min_us), format::ms(total.max_us), format::count(total.sent));
    let hint =
        trf!("Thấp nhất {least} ms, cao nhất {most} ms, trong {times} lần đo", "Lowest {least} ms, highest {most} ms, over {times} probes");
    ui.add(Label::new(RichText::new(text).small()).truncate()).on_hover_text(hint);
}

#[cfg(test)]
mod tests {
    use super::*;

    fn board(count: usize, targets: &[i64]) -> Board {
        let mut board = Board::open(None);
        board.count = count;
        for (panel, target) in board.panels.iter_mut().zip(targets) {
            panel.target = Some(*target);
        }
        board
    }

    fn shown(board: &Board) -> Vec<Option<i64>> {
        board.panels[..board.count].iter().map(|panel| panel.target).collect()
    }

    #[test]
    fn choices_are_remembered() {
        let mut board = board(3, &[12, 15]);
        board.panels[1] = Panel { target: Some(15), subject: Subject::Hop(3), shows_changes: false };
        board.period = Period { length: Length::Own(5_400_000), end: Some(77) };
        let text = board.encode();
        assert_eq!(text, "3 =5400000 12:d:1 15:3:0 -:d:1 -:d:1 -:d:1");
        let again = Board::open(Some(&text));
        assert_eq!((again.count, again.panels), (3, board.panels));
        assert_eq!(again.period, Period { length: Length::Own(5_400_000), end: None }, "mở lại thì theo hiện tại");
        assert_eq!(again.encode(), text);
    }

    #[test]
    fn broken_memory_gives_the_default_board() {
        let rest = " 1:d:1 1:d:1 1:d:1 1:d:1 1:d:1";
        assert_eq!(Board::open(Some(&format!("4 2{rest}"))).count, 4);
        let broken = ["", "rác", "3", "9 1", "1 1", "3 99", "3 =0", "3 =-5", "3 =99999999999999", "3 x"];
        for text in broken
            .map(|start| format!("{start}{rest}"))
            .iter()
            .chain(&["3 1 1:d:1".to_owned(), "3 1 a:d:1 1:d 1:d:1 1:d:1 1:d:1".to_owned()])
        {
            assert_eq!(Board::open(Some(text)).count, 0, "{text:?}");
        }
    }

    #[test]
    fn new_board_takes_targets_in_order() {
        let first_look = |targets: &[i64]| {
            let mut board = Board::open(None);
            board.settle(targets);
            shown(&board)
        };
        assert_eq!(first_look(&[4, 7, 9]), [Some(4), Some(7), Some(9)]);
        assert_eq!(first_look(&[4]), [Some(4), None], "ít nhất hai đồ thị");
        assert_eq!(first_look(&[1, 2, 3, 4, 5, 6, 7]).len(), 5, "nhiều nhất năm đồ thị");
    }

    #[test]
    fn empty_places_are_filled_once() {
        let mut board = board(3, &[9, 4]);
        board.settle(&[4, 7, 9]);
        assert_eq!(shown(&board), [Some(9), Some(4), Some(7)], "ô đã chọn thì giữ nguyên");
        board.settle(&[4, 9]);
        assert_eq!(shown(&board), [Some(9), Some(4), None], "đích bị xoá để lại ô trống");
        board.settle(&[4, 9, 12]);
        assert_eq!(shown(&board), [Some(9), Some(4), Some(12)]);
        board.panels[0].target = Some(4);
        board.settle(&[4, 9, 12]);
        assert_eq!(shown(&board), [Some(4), Some(4), Some(12)], "hai đồ thị của cùng một đích là do người dùng chọn");
    }

    #[test]
    fn hidden_places_keep_their_choice() {
        let mut board = board(5, &[1, 2, 3, 4, 5]);
        board.count = 2;
        board.settle(&[1, 2, 3, 4, 5]);
        board.count = 5;
        board.settle(&[1, 2, 3, 4, 5]);
        assert_eq!(shown(&board), [Some(1), Some(2), Some(3), Some(4), Some(5)]);
    }
}
