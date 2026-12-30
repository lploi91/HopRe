//! Một thẻ trên trang Tổng quan: tình trạng của một đích, bảng hop tô màu, các lần đổi đường và đồ thị cột.

use super::export::Request;
use super::grade::{self, Cells, DETOUR, Grade};
use super::graph::Subject;
use super::hops::{self, HopRow, Names};
use super::period::Period;
use super::sheet::Wanted;
use super::targets;
use super::theme::{BODY, SMALL, bold, palette, regular};
use super::{draw, timeline, view};
use crate::format::{self, capitalized, moment, time_ticks};
use crate::health::{Health, standing};
use crate::model::Millis;
use crate::monitor::{Monitor, Target};
use crate::route::diff::{RowKind, align};
use crate::stats::{Bucket, HopStats};
use crate::store::RouteRow;
use crate::{tr, trf};
use egui::emath::GuiRounding as _;
use egui::{
    Align, Align2, Button, Color32, Frame, Label, Layout, Popup, Rangef, Rect, RichText, Role, ScrollArea, Sense, Stroke, StrokeKind, Ui,
    WidgetInfo, pos2, vec2,
};
use std::net::IpAddr;
use std::ops::Range;

/// Mọi thẻ đều tính trên khoảng này: 10 phút gần nhất.
pub const PERIOD: Period = Period::latest(0);

/// Thẻ hẹp hơn chừng này thì dùng chữ nhỏ và bớt nút.
const ROOMY: f32 = 400.0;
/// Nhiều nhất chừng này lần đổi đường được viết ra trong một thẻ.
const MOST_CHANGES: usize = 3;

/// Cách hiện các hop đã đổi đường.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Detours {
    Marked,
    Hidden,
    Only,
}

/// Người dùng vừa làm gì trên thẻ.
pub enum Act {
    /// Mở trang của đích.
    Open(i64),
    OpenChange(i64),
    Export(Request),
}

/// Một lần đổi của một hop. `old` là `None` nếu trước đó đường chưa có hop này.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
struct Swap {
    at: Millis,
    old: Option<IpAddr>,
    new: Option<IpAddr>,
}

pub fn is_change(row: &RouteRow, since: Millis) -> bool {
    !row.baseline && row.first > since
}

/// Mỗi hop đã đổi những lần nào sau lúc `since`, theo số thứ tự hop bắt đầu từ 0.
fn swaps(routes: &[RouteRow], since: Millis) -> Vec<Vec<Swap>> {
    let mut swaps: Vec<Vec<Swap>> = Vec::new();
    for pair in routes.windows(2).filter(|pair| is_change(&pair[1], since)) {
        let (old, new) = (&pair[0].route, &pair[1].route);
        for row in align(old, new) {
            let (Some(hop), RowKind::Changed | RowKind::Added) = (row.new, row.kind) else { continue };
            swaps.resize(swaps.len().max(hop + 1), Vec::new());
            swaps[hop].push(Swap { at: pair[1].first, old: row.old.and_then(|hop| old.addr(hop)), new: new.addr(hop) });
        }
    }
    swaps
}

/// Nhãn tình trạng của đích.
fn verdict(health: &Health, destination: Option<&HopStats>, target: &Target) -> (Grade, &'static str) {
    let named = |grade: Grade| (grade, grade.name());
    match health {
        Health::Paused => return (Grade::Silent, tr!("Tạm dừng", "Paused")),
        Health::Stuck(_) => return (Grade::Poor, tr!("Không gửi được", "Cannot send")),
        Health::Starting if destination.is_none_or(|stats| stats.sent == 0) => return (Grade::Silent, tr!("Đang đo", "Measuring")),
        _ => {}
    }
    // Cổng đang canh bị hỏng thì đích cũng là kém, dù ping vẫn tốt.
    if target.ports.iter().any(|port| port.is_down) {
        return named(Grade::Poor);
    }
    let Some(stats) = destination.filter(|stats| stats.avg_us.is_some()) else {
        return named(if *health == Health::Good { Grade::Good } else { Grade::Silent });
    };
    let is_down = matches!(health, Health::Down { .. });
    // Lẻ tẻ mất một gói thì chưa phải là kém, nên khi đó xét theo trung bình.
    let latency = Grade::of_latency(stats.last_us.or(stats.avg_us), &target.rules);
    let loss = Grade::of_loss(stats.loss(), &target.rules);
    let has = |grade| latency == grade || loss == grade;
    named(match () {
        () if is_down || has(Grade::Poor) => Grade::Poor,
        () if has(Grade::Watch) => Grade::Watch,
        () => Grade::Good,
    })
}

pub struct Card<'a> {
    pub monitor: &'a Monitor,
    pub target: &'a Target,
    pub names: &'a Names,
    pub now: Millis,
    pub detours: Detours,
    /// Chỉ đánh dấu những lần đổi đường sau lúc này.
    pub since: Millis,
    /// Chiều cao cố định, ở chế độ 2 dòng. `None` là cao vừa đủ thấy hết.
    pub height: Option<f32>,
}

impl Card<'_> {
    pub fn show(&self, ui: &mut Ui, width: f32, picked: &mut Option<Subject>) -> Option<Act> {
        const PAD: f32 = 8.0;
        let palette = palette(ui);
        let frame = Frame::new().fill(palette.surface).stroke(Stroke::new(1.0, palette.line)).corner_radius(6.0).inner_margin(PAD);
        let layout = Layout::top_down(Align::Min);
        ui.allocate_ui_with_layout(vec2(width, self.height.unwrap_or(0.0)), layout, |ui| {
            frame
                .show(ui, |ui| {
                    // Đường viền chiếm 1 điểm mỗi bên.
                    ui.set_width(width - 2.0 * PAD - 2.0);
                    if let Some(height) = self.height {
                        ui.set_height(height - 2.0 * PAD - 2.0);
                    }
                    ui.spacing_mut().item_spacing.y = 4.0;
                    self.contents(ui, picked)
                })
                .inner
        })
        .inner
    }

    fn contents(&self, ui: &mut Ui, picked: &mut Option<Subject>) -> Option<Act> {
        let Self { target, now, .. } = *self;
        let range = PERIOD.range(now);
        let route = view::route_at(&target.routes, range.end - 1);
        let window = PERIOD.window(target.row.id, route, now);
        // Mười phút gần nhất luôn có sẵn trong bộ nhớ, nên không phải đợi đọc đĩa.
        let mut span = crate::history::Span::new(window);
        target.recent.iter().for_each(|round| span.add(round));
        let rows = route.map_or(Vec::new(), |row| hops::rows(&row.route, &span.stats()));
        let reached = route.is_some_and(|row| row.route.reached);
        let silent = HopStats { sent: span.series.destination.iter().map(|bucket| bucket.sent).sum(), ..HopStats::default() };
        let silent = HopStats { lost: silent.sent, ..silent };
        let destination = if reached { rows.last().map(|row| &row.stats) } else { Some(&silent) };

        let (health, status) = standing(target, now);
        let act = self.header(ui, verdict(&health, destination, target), destination, &status);
        if matches!(health, Health::Stuck(_)) || target.ports.iter().any(|port| port.is_down) {
            targets::problem(ui, &status);
        }
        let Some(RouteRow { route, .. }) = route else {
            ui.add(Label::new(RichText::new(status).small().weak()).wrap());
            return act;
        };
        // Đường đổi thì hop đang chọn có thể không còn.
        let subject = picked.filter(|subject| Subject::all(route).any(|known| known == *subject)).unwrap_or(Subject::Destination);

        let chart = if self.height.is_some() { 60.0 } else { 92.0 };
        let below = 18.0 + chart + 16.0 + 8.0 + 2.0 * ui.spacing().item_spacing.y;
        let table = |ui: &mut Ui| {
            let clicked = self.table(ui, &rows, (!reached).then_some(&silent), subject);
            (clicked, self.changes(ui))
        };
        let (clicked, change) = if self.height.is_some() {
            let most = (ui.available_height() - below - ui.spacing().item_spacing.y).max(40.0);
            let area = ScrollArea::vertical().id_salt(target.row.id).max_height(most).min_scrolled_height(40.0).auto_shrink(false);
            area.show(ui, table).inner
        } else {
            table(ui)
        };
        if let Some(clicked) = clicked {
            *picked = (clicked != Subject::Destination && clicked != subject).then_some(clicked);
        }
        ui.spacing_mut().item_spacing.y = 4.0;
        ui.add_space(8.0);
        self.bars(ui, &capitalized(&subject.name(route)), subject.buckets(&span.series), &range, chart);
        act.or(change.map(Act::OpenChange))
    }

    fn header(&self, ui: &mut Ui, (grade, verdict): (Grade, &str), destination: Option<&HopStats>, status: &str) -> Option<Act> {
        let row = &self.target.row;
        let mut act = None;
        let is_roomy = ui.available_width() >= ROOMY;
        let size = vec2(ui.available_width(), 24.0);
        ui.allocate_ui_with_layout(size, Layout::right_to_left(Align::Center), |ui| {
            ui.spacing_mut().interact_size.y = 24.0;
            ui.spacing_mut().button_padding = vec2(8.0, 2.0);
            ui.spacing_mut().item_spacing.x = 6.0;
            act = self.more(ui);
            if is_roomy {
                let open = ui.button(tr!("Mở", "Open"));
                open.widget_info(|| WidgetInfo::labeled(Role::Button, true, trf!("Mở {}", "Open {}", row.name())));
                if open.clicked() {
                    act = Some(Act::Open(row.id));
                }
            }
            ui.with_layout(Layout::left_to_right(Align::Center), |ui| {
                let loss = destination.filter(|stats| is_roomy && stats.sent > 0).map(|stats| {
                    let grade = if stats.avg_us.is_none() { Grade::Silent } else { Grade::of_loss(stats.loss(), &self.target.rules) };
                    (trf!("mất {}", "loss {}", format::percent(stats.loss())), grade)
                });
                let width = |text: &str| ui.painter().layout_no_wrap(text.to_owned(), bold(SMALL), Color32::WHITE).size().x + 24.0;
                let pills = width(verdict) + loss.as_ref().map_or(0.0, |(text, _)| width(text));
                let room = (ui.available_width() - pills).max(40.0);
                let name = ui.painter().layout_no_wrap(row.name(), bold(BODY), Color32::WHITE).size().x;
                let title = Button::new(RichText::new(row.name()).font(bold(BODY))).frame(false).truncate();
                let title = ui.add_sized([name.min(room), 24.0], title);
                title.widget_info(|| WidgetInfo::labeled(Role::Button, true, trf!("Thẻ {}, {verdict}", "Card {}, {verdict}", row.name())));
                if title.on_hover_text(trf!("{}\nBấm để mở trang chi tiết", "{}\nClick to open the details page", row.addr)).clicked()
                {
                    act = Some(Act::Open(row.id));
                }
                let addr = row.addr.to_string();
                let addr_width = ui.painter().layout_no_wrap(addr.clone(), regular(SMALL), Color32::WHITE).size().x;
                if addr != row.name() && room - name > addr_width + 12.0 {
                    ui.label(RichText::new(addr).small().weak());
                }
                grade::pill(ui, verdict, grade).on_hover_text(status);
                if let Some((text, grade)) = loss {
                    grade::pill(ui, &text, grade)
                        .on_hover_text(tr!("Mất gói tới đích trong 10 phút gần nhất", "Packet loss to the target in the last 10 minutes"));
                }
            });
        });
        act
    }

    /// Nút ba chấm.
    fn more(&self, ui: &mut Ui) -> Option<Act> {
        let row = &self.target.row;
        let (rect, response) = ui.allocate_exact_size(vec2(24.0, 24.0), Sense::click());
        response.widget_info(|| WidgetInfo::labeled(Role::Button, true, trf!("Thêm việc với {}", "More actions for {}", row.name())));
        draw::backdrop(ui.painter(), &response, false, palette(ui));
        for y in [-5.0, 0.0, 5.0] {
            ui.painter().circle_filled(rect.center() + vec2(0.0, y), 1.6, palette(ui).ink);
        }
        let shown = Popup::menu(&response).show(|ui| {
            if ui.button(tr!("Mở trang chi tiết", "Open the details page")).clicked() {
                return Some(Act::Open(row.id));
            }
            if ui.button(if row.paused { tr!("Đo tiếp", "Resume") } else { tr!("Tạm dừng", "Pause") }).clicked() {
                self.monitor.set_paused(row.id, !row.paused);
            }
            let wanted = Wanted { target: row.id, subject: Subject::Destination, shows_changes: self.detours != Detours::Hidden };
            let exports = ui.button(tr!("Xuất báo cáo", "Export report")).clicked();
            exports.then(|| Act::Export(Request { graphs: vec![wanted], range: PERIOD.range(self.now) }))
        });
        shown.and_then(|shown| shown.inner)
    }

    /// Trả về hop vừa được bấm. `silent` là số liệu của đích khi nó không nằm trong đường, vì chưa trả lời lần nào.
    fn table(&self, ui: &mut Ui, rows: &[HopRow], silent: Option<&HopStats>, subject: Subject) -> Option<Subject> {
        let palette = palette(ui);
        let is_small = ui.available_width() < ROOMY;
        let columns = Columns::fit(ui.available_rect_before_wrap().x_range(), is_small);
        let font = regular(if is_small { SMALL } else { BODY });
        let height = if self.height.is_some() { 18.0 } else { 22.0 };
        ui.spacing_mut().item_spacing.y = 0.0;

        let (head, _) = ui.allocate_exact_size(vec2(ui.available_width(), height), Sense::hover());
        let [loss, last] =
            if is_small { [tr!("Mất", "Loss"), tr!("Nay", "Now")] } else { [tr!("Mất gói", "Loss"), tr!("Hiện tại", "Latest")] };
        for (index, name) in ["Hop", tr!("Địa chỉ", "Address"), loss, last, tr!("TB", "Avg"), "Jitter"].into_iter().enumerate() {
            let align = if index == 1 { Align2::LEFT_CENTER } else { Align2::RIGHT_CENTER };
            draw::text(ui.painter(), columns.cell(index, head), align, name, regular(SMALL), palette.muted);
        }
        ui.painter().hline(head.x_range(), head.bottom(), Stroke::new(1.0, palette.line));

        let stats: Vec<HopStats> = rows.iter().map(|row| row.stats).collect();
        let cells = grade::cells(&stats, &self.target.rules);
        let swaps = if self.detours == Detours::Hidden { Vec::new() } else { swaps(&self.target.routes, self.since) };
        let mut clicked = None;
        let unseen = silent.map(|stats| (rows.len(), Some(self.target.row.addr), stats, Subject::Destination));
        let lines = rows.iter().enumerate().map(|(index, row)| (index, row.hop.addr, &row.stats, row.subject)).chain(unseen);
        for (index, addr, stats, own) in lines {
            let changed = swaps.get(index).map_or(&[][..], Vec::as_slice);
            if self.detours == Detours::Only && changed.is_empty() && own != Subject::Destination {
                continue;
            }
            let gray = Some(Grade::Silent);
            let cells = cells.get(index).copied().unwrap_or(Cells { loss: gray, last: gray, avg: gray });
            let (rect, response) = ui.allocate_exact_size(vec2(ui.available_width(), height), Sense::click());
            let is_picked = own == subject;
            let hop = if own == Subject::Destination { tr!("Đích", "Dest").into() } else { (index + 1).to_string() };
            let told = addr.map_or(tr!("không trả lời", "no reply").into(), |addr| addr.to_string());
            response.widget_info(|| {
                let times = if changed.is_empty() { String::new() } else { trf!(", {} lần đổi", ", changes: {}", changed.len()) };
                let spoken = if own == Subject::Destination { hop.clone() } else { format!("Hop {hop}") };
                let label = trf!(
                    "{}: {spoken}, {told}, mất gói {}{times}",
                    "{}: {spoken}, {told}, packet loss {}{times}",
                    self.target.row.name(),
                    format::percent(stats.loss())
                );
                WidgetInfo::selected(Role::Row, true, is_picked, label)
            });
            let painter = ui.painter_at(rect);
            if response.hovered() {
                painter.rect_filled(rect, 0.0, palette.hover);
            }
            painter.hline(rect.x_range(), rect.bottom() - 0.5, Stroke::new(1.0, palette.line));

            let mut inks = [palette.ink; 2];
            if !changed.is_empty() {
                let marked = columns.fill(0, rect).union(columns.fill(1, rect));
                painter.rect_filled(marked, 0.0, DETOUR);
                draw::diamond(&painter, pos2(rect.left() + 7.0, rect.center().y), 3.5, Color32::WHITE, Stroke::NONE);
                inks = [Color32::WHITE; 2];
            } else if addr.is_none() {
                inks[1] = palette.muted;
            }
            let strong = if own == Subject::Destination { bold(font.size) } else { font.clone() };
            draw::text(&painter, columns.cell(0, rect), Align2::RIGHT_CENTER, hop, strong, inks[0]);
            draw::address(&painter, columns.cell(1, rect), Align2::LEFT_CENTER, &told, font.clone(), inks[1]);
            let numbers = [
                (cells.loss, format::percent(stats.loss())),
                (cells.last, format::ms_or_dash(stats.last_us)),
                (cells.avg, format::ms_or_dash(stats.avg_us)),
            ];
            for (column, (grade, text)) in (2..).zip(numbers) {
                let ink = grade.map_or(palette.muted, |grade| {
                    painter.rect_filled(columns.fill(column, rect), 0.0, grade.colors().0);
                    grade.colors().1
                });
                draw::text(&painter, columns.cell(column, rect), Align2::RIGHT_CENTER, text, font.clone(), ink);
            }
            draw::text(
                &painter,
                columns.cell(5, rect),
                Align2::RIGHT_CENTER,
                format::ms_or_dash(stats.jitter_us),
                font.clone(),
                palette.ink,
            );
            if is_picked || response.has_focus() {
                painter.rect_stroke(rect, 0.0, Stroke::new(1.5, palette.latency), StrokeKind::Inside);
            }
            if response.clicked() {
                clicked = Some(own);
            }
            response.on_hover_ui_at_pointer(|ui| self.details(ui, addr, stats, cells, changed));
        }
        ui.add_space(3.0);
        clicked
    }

    fn details(&self, ui: &mut Ui, addr: Option<IpAddr>, stats: &HopStats, cells: Cells, changed: &[Swap]) {
        let told = |addr: Option<IpAddr>| addr.map_or(tr!("im lặng", "silent").into(), |addr| addr.to_string());
        let name = hops::name(self.names, addr).map_or(String::new(), |name| format!("  {name}"));
        ui.label(
            RichText::new(format!("{}{name}", addr.map_or(tr!("Không trả lời", "No reply").into(), |addr| addr.to_string()))).strong(),
        );
        if let (Some(least), Some(most)) = (stats.min_us, stats.max_us) {
            ui.label(trf!(
                "Độ trễ thấp nhất {} ms, cao nhất {} ms",
                "Lowest latency {} ms, highest {} ms",
                format::ms(least),
                format::ms(most)
            ));
        }
        if cells.is_only_here() {
            ui.label(tr!("Ô không tô: chỉ riêng router này trả lời ping ít hoặc chậm. Các hop sau vẫn tốt, nên đường truyền không hỏng.", "Uncoloured cell: only this router answers pings rarely or slowly. The hops after it are fine, so the connection is not at fault."));
        }
        for swap in changed.iter().rev().take(MOST_CHANGES) {
            let at = moment(swap.at, self.now);
            ui.label(match swap.old {
                Some(old) => trf!("{at}: đổi từ {old} sang {}", "{at}: changed from {old} to {}", told(swap.new)),
                None => trf!("{at}: thêm {}", "{at}: added {}", told(swap.new)),
            });
        }
        ui.label(RichText::new(tr!("Bấm để xem đồ thị của hop này", "Click to see the graph of this hop")).small().weak());
    }

    /// Những lần đổi đường gần nhất, mới trước. Trả về mã của lần vừa được bấm.
    fn changes(&self, ui: &mut Ui) -> Option<i64> {
        if self.detours == Detours::Hidden {
            return None;
        }
        let palette = palette(ui);
        let mut clicked = None;
        let recent: Vec<_> = self.target.routes.iter().rev().filter(|row| is_change(row, self.since)).collect();
        ui.spacing_mut().item_spacing.y = 0.0;
        for row in recent.iter().take(MOST_CHANGES) {
            let (rect, response) = ui.allocate_exact_size(vec2(ui.available_width(), 18.0), Sense::click());
            let text = format!(
                "{}  {}",
                moment(row.first, self.now),
                self.target.change(row.id).unwrap_or(tr!("Đổi đường", "Route change").into())
            );
            response.widget_info(|| {
                WidgetInfo::labeled(Role::Button, true, trf!("{}: đổi đường {text}", "{}: route change {text}", self.target.row.name()))
            });
            draw::backdrop(ui.painter(), &response, false, palette);
            draw::diamond(ui.painter(), pos2(rect.left() + 7.0, rect.center().y), 4.0, DETOUR, Stroke::NONE);
            draw::text(ui.painter(), rect.with_min_x(rect.left() + 16.0), Align2::LEFT_CENTER, text, regular(SMALL), palette.ink);
            if response.on_hover_text(tr!("Bấm để so sánh đường cũ và đường mới", "Click to compare the old and new routes")).clicked()
            {
                clicked = Some(row.id);
            }
        }
        if recent.len() > MOST_CHANGES {
            ui.label(RichText::new(trf!("và {} lần khác", "and {} more", recent.len() - MOST_CHANGES)).small().weak());
        }
        clicked
    }

    /// Mỗi lần đo một cột, tô theo mức. Cột đỏ nhạt cao hết cỡ là mất gói.
    fn bars(&self, ui: &mut Ui, name: &str, buckets: &[Bucket], range: &Range<Millis>, height: f32) {
        const AXIS: f32 = 44.0;
        const TICKS: f32 = 16.0;
        let palette = palette(ui);
        let (title, _) = ui.allocate_exact_size(vec2(ui.available_width(), 18.0), Sense::hover());
        let (whole, response) = ui.allocate_exact_size(vec2(ui.available_width(), height + TICKS), Sense::hover());
        draw::text(ui.painter(), title, Align2::LEFT_CENTER, name, bold(SMALL), palette.ink);
        response.widget_info(|| {
            WidgetInfo::labeled(Role::Image, true, trf!("Đồ thị cột của {}, {name}", "Bar graph of {}, {name}", self.target.row.name()))
        });

        let plot = Rect::from_min_max(pos2(whole.left() + AXIS, whole.top()), pos2(whole.right(), whole.top() + height));
        let axis = timeline::Axis { left: plot.left(), right: plot.right(), from: range.start, to: range.end };
        let measured: Vec<usize> = (0..buckets.len()).filter(|index| buckets[*index].sent > 0).collect();
        let latency = |bucket: &Bucket| bucket.avg_us().map(|us| us as f32 / 1000.0);
        let top = timeline::comfortable_top(measured.iter().filter_map(|index| latency(&buckets[*index]))).max(10.0) * 1.1;
        let edge = |y: f32| Rect::from_min_max(pos2(whole.left(), y - 8.0), pos2(plot.left() - 4.0, y + 8.0));
        draw::text(ui.painter(), edge(plot.top() + 8.0), Align2::LEFT_CENTER, format!("{top:.0} ms"), regular(SMALL), palette.muted);
        draw::text(ui.painter(), edge(plot.bottom() - 6.0), Align2::LEFT_CENTER, "0", regular(SMALL), palette.muted);
        for (at, label) in time_ticks(range.start, range.end, 3) {
            let spot = pos2(axis.x(at).clamp(plot.left() + 16.0, plot.right() - 16.0), plot.bottom() + 9.0);
            ui.painter().text(spot, Align2::CENTER_CENTER, label, regular(SMALL), palette.muted);
        }

        let painter = ui.painter_at(plot);
        let step = (range.end - range.start) / buckets.len().max(1) as Millis;
        let lengths = widths(&measured, (Millis::from(self.target.row.interval_ms) / step.max(1)).max(1) as usize);
        let density = ui.pixels_per_point();
        let spot = |index: usize, length: usize| {
            // Mép cột nằm đúng điểm ảnh, nếu không thì giữa các cột có vạch mờ.
            let x = |index: usize| axis.x(range.start + index as Millis * step).round_to_pixels(density);
            Rangef::new(x(index), x(index + length).max(x(index) + 1.0 / density))
        };
        for (index, length) in measured.iter().zip(&lengths) {
            let bucket = &buckets[*index];
            let x = spot(*index, *length);
            if bucket.lost > 0 {
                painter.rect_filled(Rect::from_x_y_ranges(x, plot.y_range()), 0.0, Grade::Poor.colors().0.gamma_multiply(0.42));
            }
            if let Some(ms) = latency(bucket) {
                let rise = (ms / top).min(1.0) * plot.height();
                let bar = Rect::from_x_y_ranges(x, plot.bottom() - rise.max(2.0)..=plot.bottom());
                painter.rect_filled(bar, 0.0, Grade::of_latency(bucket.avg_us(), &self.target.rules).colors().0);
            }
        }
        painter.hline(plot.x_range(), plot.bottom() - 0.5, Stroke::new(1.0, palette.line));

        let pointer = response.hover_pos();
        let found = pointer.and_then(|at| measured.iter().zip(&lengths).find(|(index, length)| spot(**index, **length).contains(at.x)));
        if let Some((index, _)) = found {
            let bucket = &buckets[*index];
            let value = bucket.avg_us().map_or(tr!("mất gói", "packet loss").into(), |us| format!("{} ms", format::ms(us)));
            response.on_hover_text_at_pointer(format!("{}  {value}", moment(range.start + *index as Millis * step, self.now)));
        }
    }
}

/// Mỗi cột rộng tới lần đo sau, để nhịp đo hơi xô lệch cũng không tạo khe hở. Ngừng đo thật thì vẫn để trống.
fn widths(measured: &[usize], usual: usize) -> Vec<usize> {
    let next = measured.iter().skip(1).map(Some).chain([None]);
    let width = |(index, next): (&usize, Option<&usize>)| match next.map(|next| next - index) {
        Some(gap) if gap * 2 <= usual * 3 + 2 => gap,
        _ => usual,
    };
    measured.iter().zip(next).map(width).collect()
}

/// Sáu cột: hop, địa chỉ, mất gói, hiện tại, trung bình, jitter.
struct Columns([Rangef; 6]);

impl Columns {
    fn fit(whole: Rangef, is_small: bool) -> Self {
        let [hop, loss, last, avg, jitter] = if is_small { [34.0, 40.0, 40.0, 40.0, 38.0] } else { [46.0, 66.0, 68.0, 60.0, 52.0] };
        let addr = (whole.span() - hop - loss - last - avg - jitter).max(0.0);
        let mut left = whole.min;
        Self([hop, addr, loss, last, avg, jitter].map(|width| {
            left += width;
            Rangef::new(left - width, left)
        }))
    }

    /// Chỗ để viết chữ.
    fn cell(&self, index: usize, row: Rect) -> Rect {
        self.fill(index, row).shrink2(vec2(4.0, 0.0))
    }

    /// Chỗ để tô màu, chừa đường kẻ dưới hàng.
    fn fill(&self, index: usize, row: Rect) -> Rect {
        Rect::from_x_y_ranges(self.0[index], row.top()..=row.bottom() - 1.0)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::alert::Rules;
    use crate::model::Port;
    use crate::monitor::PortState;
    use crate::route::testing::{DEST, ip, route};
    use crate::store::TargetRow;

    fn row(id: i64, first: Millis, path: &str) -> RouteRow {
        RouteRow { id, first, last: first, baseline: id == 1, route: route(path) }
    }

    #[test]
    fn changed_hops_are_found() {
        let routes = [row(1, 100, "1 2 3 D"), row(2, 200, "1 7 3 D"), row(3, 300, "1 7 8 3 D")];
        let swap = |at, old: Option<u8>, new: u8| Swap { at, old: old.map(ip), new: Some(ip(new)) };
        assert_eq!(
            swaps(&routes, 0),
            [vec![], vec![swap(200, Some(2), 7)], vec![swap(300, None, 8)]],
            "hop bị đẩy lùi thì không phải là đổi"
        );
        assert_eq!(swaps(&routes, 200), [vec![], vec![], vec![swap(300, None, 8)]], "đã đặt lại dấu");
        assert!(swaps(&routes[..1], 0).is_empty());
    }

    #[test]
    fn verdict_sums_up_the_target() {
        let target_row = TargetRow { id: 1, host: "a".into(), addr: DEST, interval_ms: 2500, paused: false };
        let mut target =
            Target { row: target_row, recent: Default::default(), routes: vec![], rules: Rules::default(), ports: vec![], problem: None };
        let stats = |lost, last: Option<u32>| HopStats {
            sent: 100,
            lost,
            last_us: last.map(|ms| ms * 1000),
            avg_us: Some(20_000),
            ..HopStats::default()
        };
        let silent = HopStats { sent: 100, lost: 100, ..HopStats::default() };
        let down = Health::Down { since: None };
        let told = |health: &Health, stats: &HopStats, target: &Target| verdict(health, Some(stats), target).1;
        assert_eq!(told(&Health::Good, &stats(0, Some(20)), &target), "Tốt");
        assert_eq!(told(&Health::Good, &stats(0, Some(80)), &target), "Cần chú ý");
        assert_eq!(told(&Health::Good, &stats(0, Some(150)), &target), "Kém");
        assert_eq!(told(&Health::Lossy { lost: 1, sent: 20 }, &stats(1, None), &target), "Cần chú ý", "mất một gói chưa phải là kém");
        assert_eq!(told(&Health::Good, &stats(12, Some(20)), &target), "Kém");
        assert_eq!(told(&down, &stats(3, None), &target), "Kém", "vừa mất kết nối");
        assert_eq!(told(&down, &silent, &target), "Không phản hồi");
        assert_eq!(told(&Health::Good, &silent, &target), "Tốt", "chặn ping nhưng cổng vẫn mở");
        assert_eq!(told(&Health::Starting, &HopStats::default(), &target), "Đang đo");
        assert_eq!(told(&Health::Paused, &stats(0, Some(20)), &target), "Tạm dừng");
        target.ports.push(PortState { port: Port::Tcp(443), latest: None, is_down: true, answers: true });
        assert_eq!(told(&down, &stats(0, Some(20)), &target), "Kém", "cổng hỏng");
    }

    #[test]
    fn bars_touch_unless_measuring_stopped() {
        assert_eq!(widths(&[0, 5, 11, 40], 5), [5, 6, 5, 5]);
        assert_eq!(widths(&[3], 2), [2]);
    }
}
