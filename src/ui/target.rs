//! Trang của một đích: bảng hop, đồ thị theo thời gian, và đường trước đặt cạnh đường sau mỗi lần đổi.

use super::compare::{self, Choice};
use super::export::Request;
use super::graph::{self, Subject};
use super::hops::{self, Graphs, Names};
use super::period::{self, Draft, Period};
use super::sheet::Wanted;
use super::theme::{self, BODY, SMALL, bold, regular};
use super::timeline::{self, Event, Stamp, Strip, Timeline};
use super::{draw, targets, view};
use crate::format::{capitalized, moment};
use crate::health::{Health, port_health, port_words};
use crate::history::{Comparison, History, Pick, Window};
use crate::model::Millis;
use crate::monitor::{Monitor, Target};
use crate::route::Route;
use crate::store::RouteRow;
use crate::{format, tr, trf};
use egui::{
    Align, Align2, Button, CentralPanel, ComboBox, Frame, Id, Label, Layout, Margin, Modal, Panel, RichText, Role, Sense, Stroke, Ui,
    WidgetInfo, pos2, vec2,
};
use std::collections::BTreeSet;

/// Các nhịp đo cho chọn, tính bằng ms.
const INTERVALS: [u32; 6] = [1000, 2500, 5000, 10_000, 30_000, 60_000];

fn interval_name(ms: u32) -> String {
    match ms {
        60_000 => tr!("1 phút", "1 min").into(),
        _ if INTERVALS.contains(&ms) => trf!("{} giây", "{} s", format::seconds(ms)),
        _ => tr!("nhịp riêng", "own interval").into(),
    }
}

/// Những lựa chọn khi xem một đích.
pub struct View {
    period: Period,
    /// Hai đầu của khoảng tự chọn, khi đang gõ.
    draft: Draft,
    graphs: Graphs,
    /// Các đồ thị đang ẩn vạch đổi đường.
    without_changes: BTreeSet<Subject>,
    /// `None` là so sánh lần đổi đường gần nhất.
    pick: Option<Pick>,
    /// Đang hỏi lại xem có chắc muốn xoá đích này không.
    removing: bool,
}

impl Default for View {
    fn default() -> Self {
        Self {
            period: Period::latest(0),
            draft: Draft::default(),
            graphs: Graphs::only(Subject::Destination),
            without_changes: BTreeSet::new(),
            pick: None,
            removing: false,
        }
    }
}

impl View {
    /// Mở một đích khác: mọi thứ như lúc đầu, chỉ độ dài khoảng xem là giữ nguyên.
    pub fn open(&mut self) {
        let (period, draft) = (Period { end: None, ..self.period }, std::mem::take(&mut self.draft));
        *self = Self { period, draft, ..Self::default() };
    }

    pub fn open_moment(&mut self, at: Millis, now: Millis) {
        self.period.reveal(at, now);
    }

    pub fn open_change(&mut self, target: &Target, id: i64, now: Millis) {
        self.pick = Some(Pick::Change(id));
        if let Some(route) = target.routes.iter().find(|route| route.id == id) {
            self.period.reveal(route.first, now);
        }
    }
}

/// Những thứ trang này cần đọc.
pub struct Page<'a> {
    pub monitor: &'a Monitor,
    pub history: &'a mut History,
    pub target: &'a Target,
    pub names: &'a Names,
    pub now: Millis,
}

impl Page<'_> {
    /// Trả về yêu cầu xuất hình, khi người dùng vừa bấm nút đó.
    pub fn show(&mut self, ui: &mut Ui, view: &mut View) -> Option<Request> {
        let Self { monitor, target, .. } = *self;
        let palette = theme::palette(ui);
        let mut request = None;
        if target.recent.is_empty() && target.routes.is_empty() {
            CentralPanel::default().show(ui, |ui| {
                header(ui, target, monitor, &mut view.removing);
                match &target.problem {
                    Some(problem) => targets::problem(ui, problem),
                    None => {
                        _ = ui.label(tr!(
                            "Đang đo vòng đầu tiên, vài giây nữa sẽ có số liệu.",
                            "First round in progress, data will appear in a few seconds."
                        ))
                    }
                }
            });
        } else {
            // Chưa chọn gì thì so sánh lần đổi đường gần nhất.
            let latest = target.routes.iter().rfind(|route| !route.baseline).map(|route| Pick::Change(route.id));
            let pick = view.pick.or(latest);
            self.comparison(ui, view, pick);
            let body = Frame::new().fill(palette.surface).inner_margin(Margin::symmetric(16, 12));
            CentralPanel::default().frame(body).show(ui, |ui| {
                header(ui, target, monitor, &mut view.removing);
                request = self.measurements(ui, view, pick);
            });
        }
        if view.removing {
            confirm_removal(ui, target, monitor, &mut view.removing);
        }
        request
    }

    /// Các lần đổi đường, và đường trước đặt cạnh đường sau.
    fn comparison(&mut self, ui: &mut Ui, view: &mut View, pick: Option<Pick>) {
        let Self { monitor, target, names, now, .. } = *self;
        let palette = theme::palette(ui);
        let frame = Frame::new().fill(palette.side).inner_margin(Margin::symmetric(16, 10));
        let height = ui.available_height();
        let Some(pick) = pick else {
            Panel::bottom("chưa đổi đường").frame(frame).show(ui, |ui| {
                ui.horizontal_wrapped(|ui| {
                    let since = target.routes.first().map_or(now, |route| route.first);
                    ui.label(trf!(
                        "Chưa thấy đổi đường từ {}. Khi có, đường cũ và đường mới sẽ hiện cạnh nhau ở đây.",
                        "No route changes seen since {}. When there is one, the old and new routes will appear side by side here.",
                        moment(since, now)
                    ));
                    if ui.button(tr!("So sánh hai thời điểm", "Compare two moments")).clicked() {
                        compare_two_times(target, view, now);
                    }
                });
            });
            return;
        };
        let panel = Panel::bottom("so sánh").frame(frame).resizable(true).default_size(height * 0.36);
        panel.size_range(110.0..=(height - 415.0).max(120.0)).show(ui, |ui| {
            let answer = self.history.comparison(target.row.id, pick);
            if let Some(Ok(Some(Comparison { a, b, .. }))) = answer {
                for route in [&a.route, &b.route] {
                    if route.hops.iter().flat_map(|hop| hop.addresses()).any(|addr| !names.contains_key(&addr)) {
                        monitor.ask_names(route);
                    }
                }
            }
            let choice = compare::frame(
                ui,
                |ui| compare::list(ui, target, Some(pick), now),
                |ui| match answer {
                    Some(Ok(Some(comparison))) => compare::table(ui, comparison, names, pick, now),
                    Some(Ok(None)) => _ = ui.label(tr!("Chưa có đường nào để so sánh.", "There is no route to compare yet.")),
                    Some(Err(error)) => targets::problem(ui, &trf!("Không đọc được lịch sử: {error}", "Cannot read the history: {error}")),
                    None => _ = ui.label(RichText::new(tr!("Đang đọc lịch sử…", "Reading the history…")).weak()),
                },
            );
            match choice {
                Some(Choice::Change(id)) => view.open_change(target, id, now),
                Some(Choice::TwoTimes) => compare_two_times(target, view, now),
                None => {}
            }
        });
    }

    /// Bảng hop và đồ thị của khoảng thời gian đang xem.
    fn measurements(&mut self, ui: &mut Ui, view: &mut View, pick: Option<Pick>) -> Option<Request> {
        let Self { target, names, now, .. } = *self;
        let range = view.period.range(now);
        let route = view::route_at(&target.routes, range.end - 1);
        let window = view.period.window(target.row.id, route, now);
        period_bar(ui, view, route, window, now);
        if let Some(problem) = &target.problem {
            targets::problem(ui, problem);
        }
        let Some(RouteRow { route, .. }) = route else {
            ui.label(tr!(
                "Chưa hop nào trả lời. Kiểm tra mạng của máy này, hoặc tường lửa có thể đang chặn ping.",
                "No hop has replied yet. Check this computer's network, or a firewall may be blocking pings."
            ));
            return None;
        };
        view::ask(window, now, self.history);
        let span = match view::span(target, window, now, self.history) {
            Some(Ok(span)) => span,
            Some(Err(error)) => {
                targets::problem(ui, &trf!("Không đọc được lịch sử: {error}", "Cannot read the history: {error}"));
                return None;
            }
            None => {
                ui.label(RichText::new(tr!("Đang đọc lịch sử…", "Reading the history…")).weak());
                return None;
            }
        };
        let rows = hops::rows(route, &span.stats());
        // Bảng hop được bao nhiêu chỗ thì tuỳ phần còn lại sau khi trừ đồ thị và hàng nút của nó.
        let gap = ui.spacing().item_spacing.y;
        let rest = gap + 8.0 + ui.spacing().interact_size.y + gap + timeline::least_height(view.graphs.shown(route).len());
        let most_height = (ui.available_height() - rest).max(80.0).min(hops::height(rows.len()));
        hops::show(ui, route, &rows, names, &mut view.graphs, most_height);
        ui.add_space(8.0);
        let exports = controls(ui, &mut view.graphs);

        let subjects = view.graphs.shown(route);
        let changes = graph::changes(&target.routes, &range);
        let strip = |subject: &Subject| Strip {
            key: subject.key(),
            name: subject.name(route),
            window: span.window,
            buckets: subject.buckets(&span.series),
            interval: Millis::from(target.row.interval_ms).max(span.coarsest),
            changes: changes.clone(),
            shows_changes: !view.without_changes.contains(subject),
        };
        let timeline = Timeline {
            range,
            strips: subjects.iter().map(strip).collect(),
            stamp: Stamp::Relative,
            same_target: true,
            picked: if let Some(Pick::Change(id)) = pick { Some(id) } else { None },
            marks: if let Some(Pick::Times(a, b)) = pick { Some((a, b)) } else { None },
        };
        let event = timeline::show(ui, &timeline, now, |ui, index| title(ui, view, subjects[index], route, names));
        match event {
            Some(Event::OpenChange(id)) => view.open_change(target, id, now),
            Some(Event::MoveMarks(a, b)) => view.pick = Some(Pick::Times(a, b)),
            None => {}
        }
        let wanted =
            |subject: &Subject| Wanted { target: target.row.id, subject: *subject, shows_changes: !view.without_changes.contains(subject) };
        exports.then(|| Request { graphs: subjects.iter().map(wanted).collect(), range: view.period.range(now) })
    }
}

/// Tiêu đề của một đồ thị: đổi sang hop khác, ẩn đồ thị, ẩn hiện vạch đổi đường.
fn title(ui: &mut Ui, view: &mut View, subject: Subject, route: &Route, names: &Names) {
    let name = subject.name(route);
    let View { graphs, without_changes, .. } = view;
    let switch = |ui: &mut Ui| {
        let mut shows = !without_changes.contains(&subject);
        graph::changes_switch(ui, &name, &mut shows);
        if shows {
            without_changes.remove(&subject)
        } else {
            without_changes.insert(subject)
        };
    };
    let mut chosen = None;
    graph::title(ui, switch, |ui| {
        let list = |ui: &mut Ui| {
            // Đứng đầu, vì đường dài thì danh sách hop phải cuộn mới thấy hết.
            let hidden = ui.button(tr!("Ẩn đồ thị này", "Hide this graph")).clicked().then_some(None);
            ui.separator();
            hidden.or(graph::hops(ui, route, names, subject, |other| graphs.has(other)).map(Some))
        };
        chosen = graph::menu(ui, &capitalized(&name), &trf!("Đang vẽ {name}", "Showing {name}"), list).flatten();
        graph::note(ui, &subject.detail(route, names));
    });
    match chosen {
        Some(Some(other)) if other != subject => {
            graphs.replace(subject, other, route);
            // Vẫn là đồ thị đó, nên việc ẩn vạch đi theo nó.
            if without_changes.remove(&subject) {
                without_changes.insert(other);
            } else {
                without_changes.remove(&other);
            }
        }
        Some(None) => graphs.toggle(subject, route),
        _ => {}
    }
}

/// Hàng chọn nhanh những hop có đồ thị, và nút xuất hình. Trả về `true` khi nút đó được bấm.
fn controls(ui: &mut Ui, graphs: &mut Graphs) -> bool {
    ui.horizontal(|ui| {
        ui.label(RichText::new(tr!("Theo thời gian", "Over time")).font(bold(BODY)));
        ui.selectable_value(graphs, Graphs::only(Subject::Destination), tr!("Chỉ đích", "Target only"));
        ui.selectable_value(graphs, Graphs::All, tr!("Tất cả hop", "All hops"));
        let buttons = ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
            let exports =
                ui.add_enabled(*graphs != Graphs::Some(BTreeSet::new()), Button::new(tr!("Xuất báo cáo", "Export report"))).clicked();
            ui.with_layout(Layout::left_to_right(Align::Center), |ui| {
                ui.add(
                    Label::new(
                        RichText::new(tr!(
                            "Bấm vào hop ở bảng trên để thêm hoặc bớt đồ thị",
                            "Click a hop in the table above to add or remove its graph"
                        ))
                        .small()
                        .weak(),
                    )
                    .truncate(),
                );
            });
            exports
        });
        buttons.inner
    })
    .inner
}

fn header(ui: &mut Ui, target: &Target, monitor: &Monitor, removing: &mut bool) {
    let row = &target.row;
    ui.horizontal(|ui| {
        ui.heading(row.name());
        if row.name() != row.addr.to_string() {
            address(ui, &row.addr.to_string());
        }
        ports(ui, target);
        ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
            if ui.button(tr!("Xoá", "Remove")).clicked() {
                *removing = true;
            }
            if ui.button(if row.paused { tr!("Đo tiếp", "Resume") } else { tr!("Tạm dừng", "Pause") }).clicked() {
                monitor.set_paused(row.id, !row.paused);
            }
            let choices = ComboBox::from_id_salt("nhịp đo").width(90.0).selected_text(interval_name(row.interval_ms)).show_ui(ui, |ui| {
                for ms in INTERVALS {
                    if ui.selectable_label(row.interval_ms == ms, interval_name(ms)).clicked() {
                        monitor.set_interval(row.id, ms);
                    }
                }
            });
            let label = ui.label(tr!("Đo mỗi", "Every"));
            choices.response.labelled_by(label.id);
        });
    });
}

/// Chừa cho các nút ở bên phải của dòng tên đích.
const BUTTONS: f32 = 345.0;

fn address(ui: &mut Ui, addr: &str) {
    let color = theme::palette(ui).muted;
    let width = ui.painter().layout_no_wrap(addr.to_owned(), regular(BODY), color).size().x;
    // Hẹp quá thì thà để địa chỉ rút gọn sát các nút còn hơn là mất hẳn.
    let size = vec2(width.min((ui.available_width() - BUTTONS + 50.0).max(60.0)).ceil(), 24.0);
    let (rect, response) = ui.allocate_exact_size(size, Sense::hover());
    response.widget_info(|| WidgetInfo::labeled(Role::Label, true, addr));
    draw::address(ui.painter(), rect, Align2::LEFT_CENTER, addr, regular(BODY), color);
    response.on_hover_text(addr);
}

/// Các cổng đang canh, trên cùng một dòng với tên đích.
fn ports(ui: &mut Ui, target: &Target) {
    let told = || target.ports.iter().map(|known| format!("{} {}", known.port, port_words(known)));
    let room = ui.available_width() - BUTTONS;
    let Some(worst) = target.ports.iter().map(port_health).max_by_key(Health::severity).filter(|_| room > 50.0) else {
        return;
    };
    let names: Vec<String> = target.ports.iter().map(|known| known.port.to_string()).collect();
    let text = ui.painter().layout_no_wrap(names.join(", "), regular(BODY), theme::palette(ui).muted);
    let (rect, response) = ui.allocate_exact_size(vec2((text.size().x + 24.0).min(room), 24.0), Sense::hover());
    worst.paint(ui.painter(), pos2(rect.left() + 12.0, rect.center().y), theme::palette(ui));
    let words = rect.with_min_x(rect.left() + 22.0);
    draw::text(ui.painter(), words, Align2::LEFT_CENTER, names.join(", "), regular(BODY), theme::palette(ui).muted);
    let label = trf!("Cổng đang canh: {}", "Watched ports: {}", told().collect::<Vec<_>>().join("; "));
    response.widget_info(|| WidgetInfo::labeled(Role::Label, true, &label));
    response.on_hover_ui(|ui| told().for_each(|line| _ = ui.label(line)));
}

fn confirm_removal(ui: &Ui, target: &Target, monitor: &Monitor, removing: &mut bool) {
    let modal = Modal::new(Id::unique("xoá đích")).show(ui.ctx(), |ui| {
        ui.set_width(360.0);
        ui.label(RichText::new(trf!("Xoá {}?", "Remove {}?", target.row.name())).font(bold(16.0)));
        let changes = target.routes.iter().filter(|route| !route.baseline).count();
        let kept = if changes > 0 {
            trf!("Lịch sử đo và {changes} lần đổi đường", "The history and the route changes recorded so far ({changes})")
        } else {
            tr!("Lịch sử đo", "The history").into()
        };
        ui.label(trf!(
            "{kept} của đích này sẽ mất hẳn, không lấy lại được.",
            "{kept} of this target will be gone for good and cannot be recovered."
        ));
        ui.add_space(8.0);
        ui.horizontal(|ui| {
            if ui.button(tr!("Giữ lại", "Keep")).clicked() {
                *removing = false;
            }
            if ui.button(tr!("Xoá hẳn", "Remove")).clicked() {
                monitor.remove(target.row.id);
                *removing = false;
            }
        });
    });
    if modal.should_close() {
        *removing = false;
    }
}

/// Đặt hai mốc vào phần đã đo của khoảng đang xem.
fn compare_two_times(target: &Target, view: &mut View, now: Millis) {
    let range = view.period.range(now);
    let end = range.end.min(now);
    let start = target.routes.first().map_or(range.start, |route| route.first.max(range.start)).min(end);
    let quarter = (end - start) / 4;
    view.pick = Some(Pick::Times(start + quarter, end - quarter));
}

fn period_bar(ui: &mut Ui, view: &mut View, route: Option<&RouteRow>, window: Window, now: Millis) {
    ui.horizontal_wrapped(|ui| {
        period::bar(ui, &mut view.period, &mut view.draft, now);
        if route.is_some_and(|route| route.first == window.stats_from && !route.baseline) {
            since_change(ui, &moment(window.stats_from, now));
        }
    });
}

/// Nhắc rằng bảng hop không tính cả khoảng đang xem.
fn since_change(ui: &mut Ui, at: &str) {
    let palette = theme::palette(ui);
    let text = trf!("Số liệu tính từ {at}", "Data since {at}");
    let galley = ui.painter().layout_no_wrap(text.clone(), regular(SMALL), palette.muted);
    let (rect, response) = ui.allocate_exact_size(vec2(galley.size().x + 16.0, 28.0), Sense::hover());
    response.widget_info(|| WidgetInfo::labeled(Role::Label, true, &text));
    draw::diamond(ui.painter(), pos2(rect.left() + 5.0, rect.center().y), 4.5, palette.detour, Stroke::NONE);
    ui.painter().galley(pos2(rect.left() + 16.0, rect.center().y - galley.size().y / 2.0), galley, palette.muted);
    response.on_hover_text(trf!(
        "Đường đi đổi lúc {at}, nên bảng bên dưới chỉ tính số đo từ lúc đó.",
        "Latest route change: {at}. The table below only counts measurements since then."
    ));
}
