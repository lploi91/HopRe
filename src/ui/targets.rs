//! Cột bên trái: thêm đích và danh sách các đích đang theo dõi.

use super::theme::{BODY, Palette, SMALL, bold, palette, regular};
use super::{draw, timeline};
use crate::format::{self, MINUTE};
use crate::health::{Health, standing};
use crate::model::Millis;
use crate::monitor::{Monitor, State, Target};
use crate::net::resolve::Family;
use crate::stats::Series;
use crate::{tr, trf};
use egui::{
    Align2, Button, Frame, Key, Label, Margin, Painter, Rect, Response, RichText, Role, ScrollArea, Sense, Shape, Stroke, TextEdit, Ui,
    WidgetInfo, pos2, vec2,
};

impl Health<'_> {
    /// Càng lớn càng đáng lo.
    pub(super) fn severity(&self) -> u8 {
        match self {
            Health::Down { .. } | Health::Stuck(_) => 3,
            Health::Lossy { .. } => 2,
            Health::Starting | Health::Mute | Health::Paused => 1,
            Health::Good => 0,
        }
    }

    /// Mỗi tình trạng một hình khác nhau, để không phải chỉ dựa vào màu.
    pub(super) fn paint(&self, painter: &Painter, center: egui::Pos2, palette: &Palette) {
        const RADIUS: f32 = 5.0;
        match self {
            Health::Good => _ = painter.circle_filled(center, RADIUS, palette.good),
            Health::Lossy { .. } => {
                painter.circle_stroke(center, RADIUS - 1.0, Stroke::new(2.0, palette.loss));
                painter.circle_filled(center, 2.0, palette.loss);
            }
            Health::Down { .. } | Health::Stuck(_) => {
                let square = Rect::from_center_size(center, vec2(11.0, 11.0));
                painter.rect_filled(square, 2.0, palette.loss);
                let dash = [center - vec2(3.0, 0.0), center + vec2(3.0, 0.0)];
                painter.line_segment(dash, Stroke::new(2.0, palette.surface));
            }
            Health::Paused => {
                for x in [-2.5, 2.5] {
                    let bar = Rect::from_center_size(center + vec2(x, 0.0), vec2(3.0, 10.0));
                    painter.rect_filled(bar, 1.0, palette.muted);
                }
            }
            Health::Starting | Health::Mute => _ = painter.circle_stroke(center, RADIUS - 1.0, Stroke::new(1.5, palette.muted)),
        }
    }
}

/// Đích sắp thêm.
#[derive(Default)]
pub struct Draft {
    input: String,
    family: Family,
}

/// Danh sách đích. `selected` là đích đang mở; bấm vào một đích thì trả về mã của nó.
pub fn show(ui: &mut Ui, state: &State, monitor: &Monitor, draft: &mut Draft, selected: Option<i64>, now: Millis) -> Option<i64> {
    let mut opened = None;
    adder(ui, state, monitor, draft);
    if let Some(error) = &state.disk_error {
        problem(ui, error);
    }
    ui.add_space(6.0);
    ScrollArea::vertical().auto_shrink(false).show(ui, |ui| {
        ui.spacing_mut().item_spacing.y = 2.0;
        for target in &state.targets {
            if row(ui, target, selected == Some(target.row.id), now).clicked() {
                opened = Some(target.row.id);
            }
        }
    });
    opened
}

/// Một mục ở đầu cột bên trái, kèm số việc đang xảy ra. `icon` vẽ hình vào ô vuông được cho.
pub fn entry(ui: &mut Ui, name: &str, is_open: bool, troubles: usize, icon: impl FnOnce(&Painter, Rect, &Palette)) -> bool {
    let palette = palette(ui);
    let (rect, response) = ui.allocate_exact_size(vec2(ui.available_width(), 32.0), Sense::click());
    let label = if troubles > 0 { trf!("{name}, {troubles} việc đang xảy ra", "{name}, {troubles} ongoing") } else { name.to_owned() };
    response.widget_info(|| WidgetInfo::selected(Role::ListItem, true, is_open, &label));
    draw::backdrop(ui.painter(), &response, is_open, palette);
    if troubles > 0 {
        let count = ui.painter().layout_no_wrap(troubles.to_string(), bold(SMALL), palette.surface);
        let size = vec2((count.size().x + 12.0).max(20.0), 20.0);
        let badge = Rect::from_center_size(pos2(rect.right() - 8.0 - size.x / 2.0, rect.center().y), size);
        ui.painter().rect_filled(badge, 10.0, palette.loss);
        ui.painter().galley(badge.center() - count.size() / 2.0, count, palette.surface);
    }
    let square = Rect::from_center_size(pos2(rect.left() + 15.0, rect.center().y), vec2(14.0, 14.0));
    icon(&ui.painter_at(rect), square, palette);
    draw::text(&ui.painter_at(rect), rect.with_min_x(rect.left() + 30.0), Align2::LEFT_CENTER, name, bold(BODY), palette.ink);
    response.clicked()
}

fn adder(ui: &mut Ui, state: &State, monitor: &Monitor, Draft { input, family }: &mut Draft) {
    let hint = tr!("Tên miền hoặc địa chỉ IP", "Domain or IP address");
    ui.horizontal(|ui| {
        let button = 58.0;
        let width = ui.available_width() - button - ui.spacing().item_spacing.x;
        let field = ui.add(TextEdit::singleline(input).hint_text(hint).desired_width(width).margin(vec2(8.0, 5.0)));
        field.widget_info(|| WidgetInfo::labeled(Role::TextInput, true, hint));
        let entered = field.lost_focus() && ui.input(|input| input.key_pressed(Key::Enter));
        let clicked = ui.add_sized([button, 28.0], Button::new(tr!("Thêm", "Add"))).clicked();
        if (entered || clicked) && !input.trim().is_empty() {
            monitor.add(input, *family);
            input.clear();
            field.request_focus();
        }
    });
    ui.horizontal(|ui| {
        ui.spacing_mut().item_spacing.x = 2.0;
        ui.spacing_mut().interact_size.y = 20.0;
        ui.spacing_mut().button_padding = vec2(7.0, 1.0);
        for choice in Family::ALL {
            let button = ui.selectable_value(family, choice, RichText::new(choice.name()).small());
            button.on_hover_text(match choice {
                Family::Auto => tr!(
                    "Tên miền có cả hai loại địa chỉ thì đo qua IPv4, trừ khi mạng này chỉ có IPv6",
                    "A domain name with both kinds of address is measured over IPv4, unless this network only has IPv6"
                ),
                Family::V4 => tr!("Đo tên miền qua IPv4", "Measure domain names over IPv4"),
                Family::V6 => tr!("Đo tên miền qua IPv6", "Measure domain names over IPv6"),
                Family::Both => tr!(
                    "Thêm hai đích, một qua IPv4 và một qua IPv6, để so sánh",
                    "Add two targets, one over IPv4 and one over IPv6, to compare"
                ),
            });
        }
    });
    for host in &state.adding {
        ui.label(RichText::new(trf!("Đang tìm địa chỉ của {host}…", "Looking up {host}…")).small().weak());
    }
    if let Some(error) = &state.add_error {
        problem(ui, error);
    }
}

/// Lời báo lỗi: chữ màu thường cho dễ đọc, vạch đỏ bên trái để nhận ra.
pub fn problem(ui: &mut Ui, message: &str) {
    let indent = Frame::new().inner_margin(Margin { left: 8, right: 0, top: 3, bottom: 3 });
    let rect = indent.show(ui, |ui| ui.add(Label::new(RichText::new(message).small()).wrap())).response.rect;
    ui.painter().rect_filled(Rect::from_min_size(rect.min, vec2(3.0, rect.height())), 1.0, palette(ui).loss);
}

fn row(ui: &mut Ui, target: &Target, is_selected: bool, now: Millis) -> Response {
    let palette = palette(ui);
    let (rect, response) = ui.allocate_exact_size(vec2(ui.available_width(), 50.0), Sense::click());
    let (health, status) = standing(target, now);
    let latency = target.recent.back().filter(|_| !matches!(health, Health::Starting)).and_then(|round| round.destination_rtt());
    let latency = latency.map_or("–".into(), |us| format!("{} ms", format::ms(us)));
    let changes = target.routes.iter().filter(|route| !route.baseline).count();
    let label =
        trf!("{}, {status}, {latency}, {changes} lần đổi đường", "{}, {status}, {latency}, route changes: {changes}", target.row.name());
    response.widget_info(|| WidgetInfo::selected(Role::ListItem, true, is_selected, &label));

    let painter = ui.painter_at(rect);
    draw::backdrop(&painter, &response, is_selected, palette);
    health.paint(&painter, pos2(rect.left() + 15.0, rect.top() + 17.0), palette);

    let line = |top: f32| Rect::from_min_max(pos2(rect.left() + 30.0, rect.top() + top), pos2(rect.right() - 8.0, rect.top() + top + 20.0));
    let mut first = line(7.0);
    first.max.x = draw::text(&painter, first, Align2::RIGHT_CENTER, latency, regular(BODY), palette.ink).left() - 8.0;
    if changes > 0 {
        let count = draw::text(&painter, first, Align2::RIGHT_CENTER, changes.to_string(), regular(SMALL), palette.muted);
        draw::diamond(&painter, pos2(count.left() - 9.0, first.center().y), 4.5, palette.detour, Stroke::NONE);
        first.max.x = count.left() - 20.0;
    }
    let mut name = target.row.name();
    if name != target.row.host {
        // Tên dài thì bị cắt ở cuối, nên phần phân biệt với đích IPv4 cùng tên phải đứng riêng.
        name.clone_from(&target.row.host);
        first.max.x = draw::text(&painter, first, Align2::RIGHT_CENTER, "IPv6", regular(SMALL), palette.muted).left() - 8.0;
    }
    draw::text(&painter, first, Align2::LEFT_CENTER, name, bold(BODY), palette.ink);

    let mut second = line(26.0);
    // Lời báo của máy này dài, và lúc đó đồ thị con cũng không có gì để xem.
    if !matches!(health, Health::Stuck(_)) {
        let chart = Rect::from_min_max(pos2(second.right() - 76.0, second.top() + 2.0), pos2(second.right(), second.bottom() - 2.0));
        sparkline(&painter, chart, target, now, palette);
        second.max.x = chart.left() - 8.0;
    }
    draw::text(&painter, second, Align2::LEFT_CENTER, status.as_str(), regular(SMALL), palette.muted);
    response.on_hover_ui(|ui| {
        ui.label(RichText::new(target.row.name()).strong());
        ui.label(status);
        if changes > 0 {
            ui.label(trf!("{changes} lần đổi đường đã ghi lại", "Route changes recorded: {changes}"));
        }
    })
}

/// Độ trễ tới đích trong 10 phút qua. Vạch đỏ ở dưới là chỗ mất gói.
fn sparkline(painter: &Painter, rect: Rect, target: &Target, now: Millis, palette: &Palette) {
    const STEP: Millis = 10_000;
    const LOSS: f32 = 4.0;
    let plot = rect.with_max_y(rect.bottom() - LOSS - 1.0);
    let end = (now / STEP + 1) * STEP;
    let mut series = Series::new(end - 10 * MINUTE, end, (10 * MINUTE / STEP) as usize);
    target.recent.iter().for_each(|round| series.add(round));
    let buckets = &series.destination;
    let average = |index: &usize| buckets[*index].avg_us().unwrap_or(0) as f32 / 1000.0;
    let top = timeline::comfortable_top((0..buckets.len()).filter(|i| buckets[*i].avg_us().is_some()).map(|i| average(&i))).max(1.0) * 1.15;
    let x = |index: usize| rect.left() + (index as f32 + 0.5) / buckets.len() as f32 * rect.width();
    let most_gap = (3 * Millis::from(target.row.interval_ms) / STEP + 1) as usize;
    for run in timeline::runs(buckets, most_gap) {
        let points = run.iter().map(|index| pos2(x(*index), plot.bottom() - (average(index) / top).min(1.0) * plot.height()));
        painter.add(Shape::line(points.collect(), Stroke::new(1.2, palette.latency)));
    }
    for (index, bucket) in buckets.iter().enumerate().filter(|(_, bucket)| bucket.lost > 0) {
        let height = LOSS * (bucket.lost as f32 / bucket.sent as f32).max(0.4);
        let bar = Rect::from_min_max(pos2(x(index) - 0.8, rect.bottom() - height), pos2(x(index) + 0.8, rect.bottom()));
        painter.rect_filled(bar, 0.0, palette.loss);
    }
}
