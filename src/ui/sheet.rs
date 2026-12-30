//! Tờ báo cáo: đồ thị, số liệu và các sự việc của một khoảng thời gian, xếp sẵn để lưu thành hình.

use super::draw;
use super::graph::{self, Subject};
use super::theme::{BODY, Palette, SMALL, bold, palette, regular};
use super::timeline::{self, Stamp, Strip, Timeline};
use super::view;
use crate::format::{self, capitalized};
use crate::history::{Reading, Window};
use crate::model::Millis;
use crate::monitor::{State, Target};
use crate::report::{self, Ending, Outage};
use crate::stats::Bucket;
use crate::{tr, trf};
use egui::text::LayoutJob;
use egui::{Align, Frame, Grid, Label, Layout, Rect, RichText, Sense, Stroke, TextFormat, Ui, pos2, vec2};
use std::ops::Range;

/// Bề rộng của tờ báo cáo, tính bằng điểm.
pub const WIDTH: f32 = 1200.0;
/// Mỗi đồ thị có nhiều nhất chừng này đoạn, đủ mịn cho hình có nét gấp đôi.
pub const MOST_BUCKETS: usize = 1500;

const MARGIN: f32 = 32.0;
/// Khoảng cách giữa hai dòng trong danh sách sự việc.
const ROW_GAP: f32 = 6.0;

/// Một đồ thị cần có trong hình.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Wanted {
    pub target: i64,
    pub subject: Subject,
    pub shows_changes: bool,
}

/// Mọi thứ cần để vẽ, không còn dính tới dữ liệu đang thay đổi, nên vẽ ở luồng khác được.
pub struct Sheet {
    range: Range<Millis>,
    /// Lúc đọc số đo.
    now: Millis,
    graphs: Vec<Graph>,
    targets: Vec<Facts>,
}

struct Graph {
    /// Vị trí của đích trong [`Sheet::targets`].
    owner: usize,
    subject: Subject,
    name: String,
    detail: String,
    window: Window,
    buckets: Vec<Bucket>,
    interval: Millis,
    changes: Vec<(i64, Millis)>,
    shows_changes: bool,
}

/// Chuyện gì đã xảy ra với một đích.
struct Facts {
    id: i64,
    host: String,
    addr: String,
    /// Mọi lần đo của riêng đích.
    destination: Bucket,
    outages: Vec<Outage>,
    /// Lúc nào, và đường mới khác đường cũ ở đâu. `None` khi mọi đồ thị của đích này đang ẩn vạch đổi đường.
    changes: Option<Vec<(Millis, String)>>,
}

impl Facts {
    fn read(target: &Target, reading: &Reading, range: &Range<Millis>, shows_changes: bool) -> Self {
        let changes = || {
            let changes = target.routes.iter().filter(|route| !route.baseline && range.contains(&route.first));
            changes.map(|route| (route.first, target.change(route.id).unwrap_or_default()))
        };
        Self {
            id: target.row.id,
            host: target.row.name(),
            addr: target.row.addr.to_string(),
            destination: Bucket::total(&reading.span.series.destination),
            outages: report::outages(&reading.events, range, reading.at),
            changes: shows_changes.then(|| changes().collect()),
        }
    }
}

impl Sheet {
    /// `read` trả về số đo của một đích trong đúng khoảng `range`. Đích đã bị xoá thì không có đồ thị.
    pub fn new<'a>(state: &State, wanted: &[Wanted], range: &Range<Millis>, read: impl Fn(i64) -> Option<&'a Reading>) -> Self {
        let mut sheet = Self { range: range.clone(), now: Millis::MAX, graphs: Vec::new(), targets: Vec::new() };
        for Wanted { target, subject, shows_changes } in wanted {
            let Some((target, reading)) = state.target(*target).zip(read(*target)) else { continue };
            let owner = sheet.targets.iter().position(|facts| facts.id == target.row.id).unwrap_or_else(|| {
                let shows_changes = wanted.iter().any(|other| other.target == target.row.id && other.shows_changes);
                sheet.targets.push(Facts::read(target, reading, range, shows_changes));
                sheet.targets.len() - 1
            });
            sheet.now = sheet.now.min(reading.at);
            let route = view::route_at(&target.routes, range.end - 1).map(|row| &row.route);
            sheet.graphs.push(Graph {
                owner,
                subject: *subject,
                name: route.map_or(tr!("đích", "target").into(), |route| subject.name(route)),
                detail: route.map_or(String::new(), |route| subject.detail(route, &state.names)),
                window: reading.span.window,
                buckets: subject.buckets(&reading.span.series).to_vec(),
                interval: Millis::from(target.row.interval_ms).max(reading.span.coarsest),
                changes: graph::changes(&target.routes, range),
                shows_changes: *shows_changes,
            });
        }
        sheet
    }

    pub fn is_empty(&self) -> bool {
        self.graphs.is_empty()
    }

    /// Có những đồ thị nào, của khoảng nào.
    pub fn about(&self) -> String {
        let graph = |graph: &Graph| format!("{}, {}", self.targets[graph.owner].host, graph.name);
        format!("{}: {}", report::title(&self.range), self.graphs.iter().map(graph).collect::<Vec<_>>().join("; "))
    }

    /// Tên tệp, chưa có đuôi.
    pub fn file_name(&self) -> String {
        format!("{} {}", self.name(), report::file_name(&self.range))
    }

    /// Trong một ngày thì chỉ cần giờ, dài hơn thì phải kèm ngày.
    fn spans_days(&self) -> bool {
        self.range.end - self.range.start > format::DAY
    }

    fn name(&self) -> String {
        match &self.targets[..] {
            [only] => only.host.clone(),
            _ => trf!("So sánh {} đồ thị", "Comparison of {} graphs", self.graphs.len()),
        }
    }
}

/// Vẽ cả tờ, và trả về chiều cao của nó.
pub fn show(ui: &mut Ui, sheet: &Sheet) -> f32 {
    let page = Frame::new().fill(palette(ui).surface).inner_margin(MARGIN).show(ui, |ui| {
        header(ui, sheet);
        ui.add_space(14.0);
        graphs(ui, sheet);
        ui.add_space(18.0);
        legend(ui);
        for facts in &sheet.targets {
            ui.add_space(18.0);
            facts_of(ui, sheet, facts);
        }
    });
    page.response.rect.height()
}

fn header(ui: &mut Ui, sheet: &Sheet) {
    ui.horizontal(|ui| {
        ui.label(RichText::new(sheet.name()).font(bold(28.0)));
        if let [only] = &sheet.targets[..]
            && only.addr != only.host
        {
            ui.label(RichText::new(&only.addr).font(regular(17.0)).weak());
        }
        ui.with_layout(Layout::right_to_left(Align::Center), |ui| ui.label(RichText::new("HopRe").weak()));
    });
    if sheet.targets.len() > 1 {
        let hosts: Vec<&str> = sheet.targets.iter().map(|facts| facts.host.as_str()).collect();
        ui.label(hosts.join(", "));
    }
    ui.horizontal(|ui| {
        ui.label(RichText::new(report::title(&sheet.range)).font(bold(17.0)));
        if sheet.range.end - sheet.now >= format::MINUTE {
            ui.label(RichText::new(trf!("Số đo tới {}", "Measured until {}", format::exact(sheet.now))).weak());
        }
    });
}

fn graphs(ui: &mut Ui, sheet: &Sheet) {
    let same_target = sheet.targets.len() == 1;
    let timeline = Timeline {
        range: sheet.range.clone(),
        strips: sheet.graphs.iter().map(Graph::strip).collect(),
        stamp: Stamp::Exact { with_day: sheet.spans_days() },
        same_target,
        picked: None,
        marks: None,
    };
    let each = match sheet.graphs.len() {
        0 | 1 => 260.0,
        2 => 200.0,
        3..=5 => 160.0,
        _ => 118.0,
    };
    let size = vec2(ui.available_width(), timeline::height(same_target, sheet.graphs.len(), each));
    ui.allocate_ui(size, |ui| {
        timeline::show(ui, &timeline, sheet.now, |ui, index| {
            let graph = &sheet.graphs[index];
            graph::title(
                ui,
                |ui| _ = ui.label(figures(palette(ui), &Bucket::total(&graph.buckets))),
                |ui| {
                    if !same_target {
                        ui.label(RichText::new(&sheet.targets[graph.owner].host).font(bold(BODY)));
                    }
                    ui.label(RichText::new(capitalized(&graph.name)).font(bold(SMALL)));
                    graph::note(ui, &graph.detail);
                },
            );
        });
    });
}

impl Graph {
    fn strip(&self) -> Strip<'_> {
        Strip {
            key: self.subject.key().wrapping_add(self.owner * 1000),
            name: self.name.clone(),
            window: self.window,
            buckets: &self.buckets,
            interval: self.interval,
            changes: self.changes.clone(),
            shows_changes: self.shows_changes,
        }
    }
}

/// `Thấp nhất 10,2  Trung bình 12,3  Cao nhất 88,0 ms  Mất gói 0,4%`: tên mờ, số đậm.
fn figures(palette: &Palette, total: &Bucket) -> LayoutJob {
    let mut line = LayoutJob::default();
    let mut write = |text: &str, is_number: bool| {
        let (font, color) = if is_number { (bold(SMALL), palette.ink) } else { (regular(SMALL), palette.muted) };
        line.append(text, 0.0, TextFormat::simple(font, color));
    };
    if total.sent == 0 {
        write(tr!("Không có số đo trong khoảng này", "No measurements in this period"), false);
        return line;
    }
    if let Some(average) = total.avg_us() {
        let figures = [
            (tr!("Thấp nhất ", "Lowest "), total.min_us, "    "),
            (tr!("Trung bình ", "Average "), average, "    "),
            (tr!("Cao nhất ", "Highest "), total.max_us, " ms    "),
        ];
        for (name, us, after) in figures {
            write(name, false);
            write(&format::ms(us), true);
            write(after, false);
        }
    }
    write(tr!("Mất gói ", "Packet loss "), false);
    write(&format::percent(total.lost as f32 / total.sent as f32), true);
    line
}

/// Mỗi màu và mỗi hình trong đồ thị có nghĩa gì.
fn legend(ui: &mut Ui) {
    let palette = palette(ui);
    let entry = |ui: &mut Ui, text: &str, draw: &dyn Fn(&Ui, Rect)| {
        let (key, _) = ui.allocate_exact_size(vec2(18.0, 14.0), Sense::hover());
        draw(ui, key);
        ui.label(RichText::new(text).small());
        ui.add_space(14.0);
    };
    ui.horizontal(|ui| {
        entry(ui, tr!("Độ trễ trung bình", "Average latency"), &|ui, key| {
            _ = ui.painter().hline(key.x_range(), key.center().y, Stroke::new(2.0, palette.latency));
        });
        entry(ui, tr!("Từ thấp nhất tới cao nhất", "From lowest to highest"), &|ui, key| {
            _ = ui.painter().rect_filled(key.shrink2(vec2(0.0, 2.0)), 0.0, palette.latency.gamma_multiply(0.3));
        });
        entry(ui, tr!("Mất gói, vạch càng cao càng mất nhiều", "Packet loss, taller bars mean more"), &|ui, key| {
            let bar = Rect::from_min_max(pos2(key.center().x - 3.0, key.top() + 2.0), pos2(key.center().x + 3.0, key.bottom()));
            _ = ui.painter().rect_filled(bar, 0.0, palette.loss);
        });
        entry(ui, tr!("Đổi đường", "Route change"), &|ui, key| {
            draw::diamond(ui.painter(), key.center(), 5.5, palette.detour, Stroke::NONE)
        });
        ui.label(
            RichText::new(tr!("Không có cả đường lẫn vạch đỏ là lúc không đo", "No line and no red bar means nothing was measured"))
                .small(),
        );
    });
}

/// Các lần mất kết nối ở cột trái, các lần đổi đường ở cột phải.
fn facts_of(ui: &mut Ui, sheet: &Sheet, facts: &Facts) {
    ui.separator();
    ui.add_space(6.0);
    if sheet.targets.len() > 1 {
        ui.label(RichText::new(&facts.host).font(bold(BODY)));
    }
    let most = match sheet.targets.len() {
        1 => 14,
        2 => 7,
        _ => 4,
    };
    let with_day = sheet.spans_days();
    ui.columns(2, |columns| {
        outages(&mut columns[0], facts, most, with_day);
        if let Some(changes) = &facts.changes {
            route_changes(&mut columns[1], changes, facts.destination.sent, most, with_day);
        }
    });
}

fn outages(ui: &mut Ui, facts: &Facts, most: usize, with_day: bool) {
    let outages = &facts.outages;
    let title = match (outages.len(), &facts.destination) {
        (0, total) if total.sent == 0 => return,
        (0, total) if total.lost == total.sent => tr!(
            "Đích không trả lời ping, nên không biết có mất kết nối hay không",
            "The target does not answer pings, so outages cannot be detected"
        )
        .into(),
        (0, _) => tr!("Không mất kết nối lần nào", "No outages").into(),
        (times, _) => {
            trf!("Mất kết nối {times} lần, tổng cộng {}", "Outages: {times}, {} in total", format::exact_duration(report::total(outages)))
        }
    };
    ui.label(RichText::new(title).font(bold(BODY)));
    let rows = report::longest(outages, most);
    let hidden = outages.len() - rows.len();
    Grid::new(("mất kết nối", facts.id)).num_columns(2).min_row_height(0.0).spacing(vec2(20.0, ROW_GAP)).show(ui, |ui| {
        for Outage { span, ending } in rows {
            let length = format::exact_duration(span.end - span.start);
            ui.label(format!("{} – {}", format::clock(span.start, with_day), format::clock(span.end, with_day)));
            ui.label(match ending {
                Ending::Known => length,
                Ending::Ongoing => trf!("{length}, vẫn chưa có lại", "{length}, still down"),
                Ending::Unknown => {
                    trf!("ít nhất {length}, lúc ngừng đo vẫn chưa có lại", "at least {length}, still down when monitoring stopped")
                }
            });
            ui.end_row();
        }
    });
    if hidden > 0 {
        ui.label(RichText::new(trf!("và {hidden} lần khác, đều ngắn hơn", "and {hidden} more, all shorter")).weak());
    }
}

fn route_changes(ui: &mut Ui, changes: &[(Millis, String)], measured: u32, most: usize, with_day: bool) {
    let title = match changes.len() {
        0 if measured == 0 => return,
        0 => tr!("Không đổi đường lần nào", "No route changes").into(),
        times => trf!("Đổi đường {times} lần", "Route changes: {times}"),
    };
    ui.label(RichText::new(title).font(bold(BODY)));
    let hidden = changes.len().saturating_sub(most);
    for (at, text) in &changes[hidden..] {
        ui.horizontal_top(|ui| {
            ui.spacing_mut().item_spacing.x = 20.0;
            ui.label(format::clock(*at, with_day));
            ui.add(Label::new(text).wrap());
        });
    }
    if hidden > 0 {
        ui.label(RichText::new(trf!("và {hidden} lần trước đó", "and {hidden} earlier")).weak());
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::alert::{EventRow, Topic};
    use crate::format::MINUTE;
    use crate::history::Span;
    use crate::lang::testing::in_english;
    use crate::report::Unit;
    use crate::route::testing::{DEST, round, route};
    use crate::store::{RouteRow, TargetRow};
    use crate::ui::{period, theme};
    use egui_kittest::Harness;
    use egui_kittest::kittest::NodeT;
    use std::collections::{HashMap, VecDeque};

    /// Một giờ trọn, cách đây hơn một năm.
    fn hour() -> Range<Millis> {
        Unit::Hour.around(1_700_000_000_000)
    }

    fn target(id: i64, host: &str, changes: &[(Millis, &str)]) -> Target {
        let row = TargetRow { id, host: host.into(), addr: DEST, interval_ms: 2500, paused: false };
        let route = |(index, (first, path)): (usize, &(Millis, &str))| RouteRow {
            id: id * 10 + index as i64,
            first: *first,
            last: *first,
            baseline: index == 0,
            route: route(path),
        };
        Target {
            row,
            recent: VecDeque::new(),
            routes: changes.iter().enumerate().map(route).collect(),
            rules: Default::default(),
            ports: Vec::new(),
            problem: None,
        }
    }

    /// Mỗi 10 giây một vòng `text` trong khoảng đo được.
    fn reading(id: i64, measured: Range<Millis>, text: &str, events: Vec<EventRow>) -> Reading {
        let mut span = Span::new(period::split(id, &hour(), MOST_BUCKETS));
        measured.clone().step_by(10_000).for_each(|at| span.add(&round(at, text)));
        Reading { at: measured.end, span, events }
    }

    fn outage(first: Millis, last: Millis) -> EventRow {
        EventRow { id: first, target: 1, topic: Topic::Ping, first, last: Some(last), cut: false, detail: String::new() }
    }

    fn sheet(targets: Vec<Target>, wanted: &[(i64, Subject, bool)], readings: &HashMap<i64, Reading>) -> Sheet {
        let state = State { targets, ..State::default() };
        let wanted: Vec<_> =
            wanted.iter().map(|(target, subject, shows)| Wanted { target: *target, subject: *subject, shows_changes: *shows }).collect();
        Sheet::new(&state, &wanted, &hour(), |id| readings.get(&id))
    }

    /// Mọi chữ trên tờ báo cáo, theo thứ tự.
    fn words(sheet: Sheet) -> Vec<String> {
        let builder = Harness::builder().with_size([WIDTH, 1600.0]).with_context_setup(theme::install);
        let harness = builder.build_ui(move |ui| _ = show(ui, &sheet));
        let nodes = harness.root().children_recursive();
        nodes.filter_map(|node| node.accesskit_node().value().or(node.accesskit_node().label())).collect()
    }

    #[test]
    fn sheet_tells_what_happened() {
        let Range { start, end } = hour();
        let changes = [(start - MINUTE, "1 2 D"), (start + 20 * MINUTE, "1 7 8 D"), (end, "1 2 D")];
        let events = vec![outage(start - 5 * MINUTE, start + MINUTE), outage(start + 30 * MINUTE, start + 32 * MINUTE + 5000)];
        let readings = HashMap::from([(1, reading(1, start..end, "1 7 8 D", events))]);
        let sheet = sheet(vec![target(1, "a.vn", &changes)], &[(1, Subject::Destination, true), (1, Subject::Hop(1), false)], &readings);
        assert_eq!(sheet.file_name(), format!("a.vn {}", report::file_name(&hour())));
        assert_eq!(sheet.about(), format!("{}: a.vn, hop 4, đích; a.vn, hop 2", report::title(&hour())));
        let words = words(sheet);
        let has = |text: &str| assert!(words.iter().any(|word| word == text), "thiếu “{text}” trong {words:#?}");
        has("a.vn");
        has("9.9.9.9");
        has(&report::title(&hour()));
        has("Hop 4, đích");
        has("Hop 2");
        has("Thấp nhất 10,0    Trung bình 10,0    Cao nhất 10,0 ms    Mất gói 0%");
        has("Mất kết nối 2 lần, tổng cộng 3 phút 5 giây");
        has(&format!("{} – {}", format::clock(start, false), format::clock(start + MINUTE, false)));
        has("2 phút 5 giây");
        has("Đổi đường 1 lần");
        has("Khác ở hop 2–3, dài hơn 1 hop");
        assert!(!words.iter().any(|word| word.starts_with("Số đo tới")), "cả khoảng đã qua");
    }

    #[test]
    fn missing_measurements_are_not_called_good() {
        let Range { start, end } = hour();
        let targets = || vec![target(1, "a.vn", &[(start, "1 2")]), target(2, "b.vn", &[(start, "1 D")]), target(3, "c.vn", &[])];
        let readings = HashMap::from([
            (1, reading(1, start..start + 30 * MINUTE, "1 2 *", vec![])),
            (2, reading(2, start..start, "", vec![])),
            (3, reading(3, end..end, "", vec![])),
        ]);
        let all = [1, 2, 3, 77].map(|id| (id, Subject::Destination, id != 2));
        let sheet = sheet(targets(), &all, &readings);
        assert_eq!(sheet.name(), "So sánh 3 đồ thị", "đích đã xoá thì không có đồ thị");
        let words = words(sheet);
        let times = |text: &str| words.iter().filter(|word| word.contains(text)).count();
        assert_eq!(times("Đích không trả lời ping, nên không biết"), 1);
        assert_eq!(times("Không mất kết nối lần nào"), 0);
        assert_eq!(times("Không có số đo trong khoảng này"), 2);
        assert_eq!(times("Không đổi đường lần nào"), 1, "đích thứ hai và thứ ba không có số đo");
        assert_eq!(times("Mất gói 100%"), 1);
        assert_eq!(times("Số đo tới"), 1);
    }

    #[test]
    fn long_lists_are_shortened() {
        let Range { start, end } = hour();
        let events = (0..20).map(|n| outage(start + n * 2 * MINUTE, start + n * 2 * MINUTE + 5000 + n * 1000)).collect();
        let changes: Vec<_> = (0..20).map(|n| (start + n * MINUTE, if n % 2 == 0 { "1 2 D" } else { "1 7 D" })).collect();
        let readings = HashMap::from([(1, reading(1, start..end, "1 2 D", events))]);
        let words = words(sheet(vec![target(1, "a.vn", &changes)], &[(1, Subject::Destination, true)], &readings));
        let has = |text: &str| words.iter().any(|word| word == text);
        assert!(has("Mất kết nối 20 lần, tổng cộng 4 phút 50 giây") && has("và 6 lần khác, đều ngắn hơn"), "{words:#?}");
        assert!(has("24 giây") && !has("5 giây"), "giữ những lần dài nhất");
        assert!(has("Đổi đường 19 lần") && has("và 5 lần trước đó"), "{words:#?}");
        let shows = |n| has(&format::clock(start + n * MINUTE, false));
        assert!(shows(19) && shows(6) && !shows(5), "giữ những lần gần đây nhất");
    }

    #[test]
    fn hidden_changes_are_not_listed() {
        let Range { start, end } = hour();
        let targets = [1, 2].map(|id| target(id, &format!("t{id}"), &[(start - 1, "1 7 D"), (start, "1 2 D")]));
        let readings = [1, 2].map(|id| (id, reading(id, start..end, "1 2 D", vec![])));
        let wanted = [(1, Subject::Destination, false), (2, Subject::Destination, true)];
        let words = words(sheet(targets.into(), &wanted, &readings.into()));
        let times = |text: &str| words.iter().filter(|word| *word == text).count();
        assert_eq!((times("Đổi đường 1 lần"), times("Không mất kết nối lần nào")), (1, 2), "{words:#?}");
    }

    #[test]
    fn starting_again_is_not_a_change() {
        let Range { start, end } = hour();
        let mut restarted = target(1, "a.vn", &[(start - 1, "1 7 D"), (start, "1 2 D")]);
        restarted.routes[1].baseline = true;
        let readings = HashMap::from([(1, reading(1, start..end, "1 2 D", vec![]))]);
        let words = words(sheet(vec![restarted], &[(1, Subject::Destination, true)], &readings));
        assert!(words.iter().any(|word| word == "Không đổi đường lần nào"), "{words:#?}");
    }

    #[test]
    fn dates_are_written_only_when_there_are_several() {
        let spans_days = |range| Sheet { range, now: 0, graphs: Vec::new(), targets: Vec::new() }.spans_days();
        assert_eq!([Unit::Hour, Unit::Day, Unit::Month].map(|unit| spans_days(unit.around(1_700_000_000_000))), [false, false, true]);
    }

    #[test]
    fn many_targets_share_one_page() {
        let Range { start, end } = hour();
        let targets = (1..=3).map(|id| target(id, &format!("t{id}"), &[(start, "1 D")]));
        let readings = (1..=3).map(|id| (id, reading(id, start..end, "1 D", vec![]))).collect();
        let all = [1, 2, 3, 1].map(|id| (id, Subject::Destination, true));
        let words = words(sheet(targets.collect(), &all, &readings));
        assert!(words.iter().any(|word| word == "t1, t2, t3"), "{words:#?}");
        assert_eq!(words.iter().filter(|word| *word == "Không mất kết nối lần nào").count(), 3, "mỗi đích một lần, dù có hai đồ thị");
    }

    #[test]
    fn sheet_can_be_written_in_english() {
        let Range { start, end } = hour();
        let changes = [(start - MINUTE, "1 2 D"), (start + 20 * MINUTE, "1 7 8 D")];
        let events = vec![outage(start + 30 * MINUTE, start + 32 * MINUTE + 5000)];
        let readings = HashMap::from([(1, reading(1, start..end - MINUTE, "1 7 8 D", events)), (2, reading(2, start..end, "1 *", vec![]))]);
        let targets = || vec![target(1, "a.vn", &changes), target(2, "b.vn", &[(start, "1")])];
        let wanted = [(1, Subject::Destination, true), (1, Subject::Hop(2), true), (2, Subject::Destination, true)];
        let told = in_english(&[], || {
            let sheet = sheet(targets(), &wanted, &readings);
            [sheet.about(), sheet.file_name(), words(sheet).join("\n")].join("\n")
        });
        for text in [
            "Comparison of 3 graphs",
            "Lowest 10.0    Average 10.0    Highest 10.0 ms    Packet loss 0%",
            "Outages: 1, 2 min 5 s in total",
            "Route changes: 1",
        ] {
            assert!(told.contains(text), "thiếu “{text}”:\n{told}");
        }
        assert!(!told.contains("TB") && !told.contains("Cao"), "{told}");
    }
}
