//! Trang cảnh báo: báo khi nào, canh những cổng nào, và nhật ký các sự việc.

use super::outlets::Outlets;
use super::theme::{BODY, Palette, SMALL, bold, outlined, palette, regular};
use super::{Jump, draw, targets};
use crate::alert::{EventRow, Limit, Rules, Topic};
use crate::format::{self, capitalized};
use crate::health::{port_health, port_words};
use crate::model::{Millis, Port};
use crate::monitor::{Monitor, PortState, State, Target};
use crate::{tr, trf};
use egui::{
    Align, Align2, CentralPanel, Checkbox, Color32, DragValue, Frame, Key, Label, Layout, Margin, Painter, Panel, Popup,
    PopupCloseBehavior, Pos2, Rangef, Rect, RichText, Role, ScrollArea, Sense, Shape, Stroke, StrokeKind, TextEdit, Ui, UiBuilder,
    WidgetInfo, pos2, vec2,
};
use std::cmp::Reverse;
use std::collections::HashMap;
use std::num::NonZeroU16;
use std::ops::RangeInclusive;

/// Tên của trang này trong phần nhớ cho lần mở sau.
pub const SETTING: &str = "cảnh báo";

/// Những gì đang làm dở trên trang này.
#[derive(Default)]
pub struct Alerts {
    /// Quy tắc đang hiện trên bảng. Chỉ trang này sửa quy tắc nên không cần đọc lại từ luồng gom; đọc lại thì ô vừa
    /// bấm sẽ nháy về giá trị cũ, và số đang kéo dở sẽ bị mất.
    rules: HashMap<i64, Rules>,
    draft: Draft,
    outlets: Outlets,
}

impl Alerts {
    /// Trả về sự việc người dùng vừa bấm vào để xem.
    pub fn show(&mut self, ui: &mut Ui, monitor: &Monitor, state: &State, now: Millis) -> Option<Jump> {
        let palette = palette(ui);
        let height = ui.available_height();
        let frame = Frame::new().fill(palette.side).inner_margin(Margin::symmetric(16, 10));
        let events = events(state);
        let panel = if events.is_empty() {
            // Khung kéo được thì co theo chữ bên trong rồi giữ luôn chiều cao đó, nên lúc trống phải là một khung khác.
            Panel::bottom("nhật ký trống").frame(frame)
        } else {
            let size = (height - ABOVE).min(height * 0.45).max(150.0);
            let range = 110.0..=(height - 330.0).max(120.0);
            Panel::bottom("nhật ký").frame(frame).resizable(true).default_size(size).size_range(range)
        };
        let journal = panel.show(ui, |ui| {
            ui.label(RichText::new(tr!("Nhật ký", "Log")).font(bold(BODY)));
            journal(ui, &events, now)
        });
        let body = Frame::new().fill(palette.surface).inner_margin(Margin::symmetric(16, 12));
        CentralPanel::default().frame(body).show(ui, |ui| {
            ui.heading(tr!("Cảnh báo", "Alerts"));
            ui.add_space(4.0);
            self.outlets.show(ui, monitor, state, now);
            ui.add_space(8.0);
            ui.horizontal(|ui| {
                ui.label(RichText::new(tr!("Báo khi", "Alert when")).font(bold(BODY)));
                let note = tr!(
                    "Độ trễ là trung bình của một phút, mất gói là tỉ lệ trong 5 phút",
                    "Latency is a one-minute average, packet loss is the rate over 5 minutes"
                );
                ui.add(Label::new(RichText::new(note).small().weak()).truncate());
            });
            if state.targets.is_empty() {
                ui.label(tr!(
                    "Chưa theo dõi đích nào. Thêm đích ở cột bên trái, rồi chọn điều cần báo ở đây.",
                    "No targets yet. Add one in the left column, then choose what to be alerted about here."
                ));
            } else {
                self.table(ui, monitor, state);
            }
        });
        journal.inner
    }

    /// Mỗi đích một hàng, mỗi điều cần báo một cột.
    fn table(&mut self, ui: &mut Ui, monitor: &Monitor, state: &State) {
        ScrollArea::horizontal().id_salt("cả bảng quy tắc").auto_shrink(false).show(ui, |ui| {
            ui.set_min_width(Columns::LEAST);
            let columns = Columns::fit(ui.available_rect_before_wrap().x_range());
            columns.header(ui);
            ScrollArea::vertical().id_salt("bảng quy tắc").min_scrolled_height(ROW).auto_shrink(false).show(ui, |ui| {
                ui.spacing_mut().item_spacing.y = 0.0;
                for target in &state.targets {
                    ui.push_id(target.row.id, |ui| self.row(ui, monitor, target, &columns));
                }
            });
        });
    }

    fn row(&mut self, ui: &mut Ui, monitor: &Monitor, target: &Target, columns: &Columns) {
        let (id, host) = (target.row.id, &target.row.name());
        let palette = palette(ui);
        let top = ui.cursor().top();
        let place = |x: Rangef| Rect::from_x_y_ranges(x, top..=top + ROW);
        draw::text(ui.painter(), place(columns.host), Align2::LEFT_CENTER, host, regular(BODY), palette.ink);

        let rules = self.rules.entry(id).or_insert(target.rules);
        let mut is_done = false;
        let mut cell = |x: Rangef, add: &mut dyn FnMut(&mut Ui) -> bool| {
            let layout = Layout::left_to_right(Align::Center);
            is_done |= add(&mut ui.new_child(UiBuilder::new().id_salt(x.min as i32).max_rect(place(x)).layout(layout)));
        };
        cell(columns.down, &mut |ui| tick(ui, &mut rules.down, &trf!("Báo khi {host} mất kết nối", "Alert when {host} is down")));
        cell(columns.route, &mut |ui| {
            tick(ui, &mut rules.route, &trf!("Báo khi {host} đổi đường", "Alert when the route to {host} changes"))
        });
        cell(columns.slow, &mut |ui| limit(ui, &mut rules.slow, (tr!("độ trễ", "latency"), "ms"), 1..=10_000, host));
        cell(columns.loss, &mut |ui| limit(ui, &mut rules.loss, (tr!("mất gói", "packet loss"), "%"), 1..=99, host));
        if is_done {
            monitor.set_rules(id, *rules);
        }

        // Nhiều cổng thì xuống dòng, và cả hàng cao theo.
        let layout = Layout::left_to_right(Align::Center).with_main_wrap(true);
        let area = Rect::from_x_y_ranges(columns.ports, top + 4.0..=top + ROW - 4.0);
        let mut ports = ui.new_child(UiBuilder::new().id_salt("cổng").max_rect(area).layout(layout));
        ports.spacing_mut().item_spacing = vec2(6.0, 4.0);
        for known in &target.ports {
            if chip(&mut ports, known, host) {
                monitor.remove_port(id, known.port);
            }
        }
        if let Some(port) = self.draft.show(&mut ports, target) {
            monitor.add_port(id, port);
        }
        let bottom = (ports.min_rect().bottom() + 4.0).max(top + ROW);
        let whole = Rect::from_x_y_ranges(columns.host.min..=columns.ports.max, top..=bottom);
        ui.painter().hline(whole.x_range(), bottom - 0.5, Stroke::new(1.0, palette.line));
        ui.allocate_rect(whole, Sense::hover());
    }
}

/// Phần phía trên nhật ký cần chừng này để thấy được năm đích. Cửa sổ thấp thì nhật ký nhường chỗ.
const ABOVE: f32 = 440.0;
/// Hàng của một đích khi các cổng nằm gọn trong một dòng.
const ROW: f32 = 36.0;

/// Vị trí ngang của các cột.
struct Columns {
    host: Rangef,
    down: Rangef,
    route: Rangef,
    slow: Rangef,
    loss: Rangef,
    ports: Rangef,
}

impl Columns {
    const DOWN: f32 = 86.0;
    const ROUTE: f32 = 76.0;
    const SLOW: f32 = 114.0;
    const LOSS: f32 = 98.0;
    const FIXED: f32 = Self::DOWN + Self::ROUTE + Self::SLOW + Self::LOSS + Self::MARGIN;
    const LEAST_HOST: f32 = 100.0;
    /// Vừa đủ cho một cổng trên mỗi dòng.
    const LEAST_PORTS: f32 = 112.0;
    /// Chừa cho thanh cuộn dọc.
    const MARGIN: f32 = 12.0;
    /// Hẹp hơn mức này thì phải cuộn ngang.
    const LEAST: f32 = Self::FIXED + Self::LEAST_HOST + Self::LEAST_PORTS;

    fn fit(whole: Rangef) -> Self {
        let rest = whole.span() - Self::FIXED;
        let host = (rest * 0.4).clamp(Self::LEAST_HOST, 230.0);
        let mut left = whole.min;
        let mut next = |width: f32| {
            left += width;
            Rangef::new(left - width, left - 8.0)
        };
        Self {
            host: next(host),
            down: next(Self::DOWN),
            route: next(Self::ROUTE),
            slow: next(Self::SLOW),
            loss: next(Self::LOSS),
            ports: next(rest - host + 8.0),
        }
    }

    fn header(&self, ui: &mut Ui) {
        let palette = palette(ui);
        let (rect, _) = ui.allocate_exact_size(vec2(ui.available_width(), 22.0), Sense::hover());
        let names = [
            (self.host, tr!("Đích", "Target")),
            (self.down, tr!("Mất kết nối", "Down")),
            (self.route, tr!("Đổi đường", "Route")),
            (self.slow, tr!("Độ trễ quá", "Latency over")),
            (self.loss, tr!("Mất gói quá", "Loss over")),
            (self.ports, tr!("Cổng cần canh", "Ports to watch")),
        ];
        for (x, name) in names {
            let place = Rect::from_x_y_ranges(x, rect.y_range());
            draw::text(ui.painter(), place, Align2::LEFT_CENTER, name, regular(SMALL), palette.muted);
        }
        ui.painter().hline(self.host.min..=self.ports.max, rect.bottom(), Stroke::new(1.0, palette.line));
    }
}

/// Ô đánh dấu trong bảng, tên cột đã nói nó là gì.
fn tick(ui: &mut Ui, on: &mut bool, name: &str) -> bool {
    let response = outlined(ui, |ui| ui.add(Checkbox::without_text(on)));
    response.widget_info(|| WidgetInfo::selected(Role::CheckBox, true, *on, name));
    response.changed()
}

/// Bật tắt và sửa một mức. Trả về `true` khi đã sửa xong, không phải từng bước trong lúc đang kéo.
fn limit(ui: &mut Ui, limit: &mut Limit, (what, unit): (&str, &str), range: RangeInclusive<u32>, host: &str) -> bool {
    let ticked = tick(ui, &mut limit.on, &trf!("Báo khi {host} {what} quá mức", "Alert when {what} of {host} is over the limit"));
    let value = DragValue::new(&mut limit.value).range(range).speed(1.0).suffix(format!(" {unit}")).update_while_editing(false);
    let field = ui.add_enabled(limit.on, value);
    field.widget_info(|| WidgetInfo {
        label: Some(trf!("Mức {what} của {host}, {unit}", "{host} {what} limit, {unit}")),
        ..WidgetInfo::drag_value(limit.on, f64::from(limit.value))
    });
    ticked || field.drag_stopped() || field.changed() && !field.dragged()
}

/// Một cổng đang canh: tình trạng, tên, và nút thôi canh. Trả về `true` khi nút đó được bấm.
fn chip(ui: &mut Ui, known: &PortState, host: &str) -> bool {
    const HEIGHT: f32 = 26.0;
    let palette = palette(ui);
    let (name, words) = (known.port.to_string(), port_words(known));
    let text = ui.painter().layout_no_wrap(name.clone(), regular(BODY), palette.ink);
    let (rect, response) = ui.allocate_exact_size(vec2(text.size().x + 45.0, HEIGHT), Sense::hover());
    response
        .widget_info(|| WidgetInfo::labeled(Role::Label, true, trf!("Cổng {name} của {host}: {words}", "Port {name} of {host}: {words}")));
    ui.painter().rect_filled(rect, 5.0, palette.hover);
    port_health(known).paint(ui.painter(), pos2(rect.left() + 13.0, rect.center().y), palette);
    ui.painter().galley(pos2(rect.left() + 24.0, rect.center().y - text.size().y / 2.0), text, palette.ink);
    response.on_hover_text(capitalized(&words));

    let close = ui.interact(rect.with_min_x(rect.right() - 22.0), ui.scope_id().with(("thôi canh", known.port)), Sense::click());
    close.widget_info(|| WidgetInfo::labeled(Role::Button, true, trf!("Thôi canh {name} của {host}", "Stop watching {name} of {host}")));
    if close.has_focus() {
        ui.painter().rect_stroke(close.rect, 5.0, Stroke::new(1.5, palette.latency), StrokeKind::Inside);
    }
    let color = if close.hovered() { palette.ink } else { palette.muted };
    let center = close.rect.center();
    for corner in [vec2(3.5, 3.5), vec2(3.5, -3.5)] {
        ui.painter().line_segment([center - corner, center + corner], Stroke::new(1.5, color));
    }
    close.on_hover_text(trf!("Thôi canh {name}", "Stop watching {name}")).clicked()
}

/// Cổng đang gõ để thêm.
#[derive(Default)]
struct Draft {
    is_udp: bool,
    number: String,
    problem: Option<String>,
}

impl Draft {
    fn read(&self, target: &Target) -> Result<Port, String> {
        let number =
            self.number.trim().parse::<NonZeroU16>().map_err(|_| tr!("Số cổng từ 1 tới 65535", "A port number is from 1 to 65535"))?.get();
        let port = if self.is_udp { Port::Udp(number) } else { Port::Tcp(number) };
        let is_known = target.ports.iter().any(|known| known.port == port);
        if is_known { Err(trf!("Đang canh {port} rồi", "Already watching {port}")) } else { Ok(port) }
    }

    /// Nút thêm cổng và ô nhập của nó. Trả về cổng vừa nhập xong.
    fn show(&mut self, ui: &mut Ui, target: &Target) -> Option<Port> {
        let button = ui.button(tr!("Thêm cổng", "Add port"));
        button.widget_info(|| WidgetInfo::labeled(Role::Button, true, trf!("Thêm cổng cho {}", "Add a port for {}", target.row.name())));
        let is_opening = button.clicked();
        if is_opening {
            (self.number, self.problem) = (String::new(), None);
        }
        // Thêm một cổng thì nút này có mã nhận dạng khác, nên ô nhập phải có mã riêng.
        let popup = Popup::from_toggle_button_response(&button).id(ui.scope_id().with("thêm cổng"));
        popup.close_behavior(PopupCloseBehavior::CloseOnClickOutside).show(|ui| self.form(ui, target, is_opening))?.inner
    }

    fn form(&mut self, ui: &mut Ui, target: &Target, is_opening: bool) -> Option<Port> {
        ui.set_width(230.0);
        let mut entered = false;
        ui.horizontal(|ui| {
            for (is_udp, name) in [(false, "TCP"), (true, "UDP")] {
                if ui.selectable_value(&mut self.is_udp, is_udp, name).changed() {
                    self.problem = None;
                }
            }
            let number = TextEdit::singleline(&mut self.number).hint_text(tr!("Số cổng", "Port number")).desired_width(f32::INFINITY);
            let field = outlined(ui, |ui| ui.add(number));
            field.widget_info(|| WidgetInfo::labeled(Role::TextInput, true, tr!("Số cổng", "Port number")));
            if is_opening {
                field.request_focus();
            }
            if field.changed() {
                self.problem = None;
            }
            entered = field.lost_focus() && ui.input(|input| input.key_pressed(Key::Enter));
        });
        if let Some(problem) = &self.problem {
            targets::problem(ui, problem);
        } else {
            let note = if self.is_udp {
                tr!(
                    "Cổng UDP có thể im lặng dù đang chạy. Khi đó chỉ báo được lúc máy đích từ chối.",
                    "A UDP port can be silent even when it is running. In that case an alert is only possible when the target refuses."
                )
            } else {
                tr!("Nối thử 10 giây một lần, rồi ngắt ngay.", "Tries to connect every 10 seconds, then disconnects at once.")
            };
            ui.label(RichText::new(note).small().weak());
        }
        if !(ui.button(tr!("Canh cổng này", "Watch this port")).clicked() || entered) {
            return None;
        }
        let port = self.read(target).map_err(|problem| self.problem = Some(problem)).ok();
        if port.is_some() {
            ui.close();
        }
        port
    }
}

/// Các sự việc cùng đích của chúng, mới nhất ở trên.
fn events(state: &State) -> Vec<(&EventRow, &Target)> {
    let mut events: Vec<_> = state.events.iter().rev().filter_map(|event| Some((event, state.target(event.target)?))).collect();
    // Có việc phải đợi một lúc mới chắc chắn, nên thứ tự ghi không hẳn là thứ tự xảy ra.
    events.sort_by_key(|(event, _)| Reverse(event.first));
    events
}

/// Mỗi sự việc một dòng. Trả về sự việc vừa được bấm.
fn journal(ui: &mut Ui, events: &[(&EventRow, &Target)], now: Millis) -> Option<Jump> {
    const LINE: f32 = 28.0;
    if events.is_empty() {
        ui.label(
            RichText::new(tr!(
                "Chưa có sự việc nào. Lúc mất kết nối, đổi đường hay cổng hỏng sẽ được ghi lại ở đây.",
                "No events yet. Lost connections, route changes and failed ports will be recorded here."
            ))
            .weak(),
        );
        return None;
    }
    let mut jump = None;
    let list = ScrollArea::vertical().id_salt("các sự việc").min_scrolled_height(LINE).auto_shrink(false);
    ui.spacing_mut().item_spacing.y = 0.0;
    list.show_rows(ui, LINE, events.len(), |ui, visible| {
        for (event, target) in &events[visible] {
            if entry(ui, event, target, LINE, now) {
                let route = event.route().filter(|id| target.routes.iter().any(|route| route.id == *id));
                jump = Some(route.map_or(Jump::Moment { target: target.row.id, at: event.first }, Jump::Change));
            }
        }
    });
    jump
}

fn entry(ui: &mut Ui, event: &EventRow, target: &Target, height: f32, now: Millis) -> bool {
    let palette = palette(ui);
    let (rect, response) = ui.allocate_exact_size(vec2(ui.available_width(), height), Sense::click());
    let (at, host) = (format::moment(event.first, now), &target.row.name());
    let what = capitalized(&event.words(event.route().and_then(|id| target.change(id)).as_deref()));
    let length = event.length(now);
    response.widget_info(|| {
        let length = length.as_ref().map_or(String::new(), |length| format!(", {length}"));
        WidgetInfo::selected(Role::ListItem, true, false, trf!("{what}, {host}, lúc {at}{length}", "{what}, {host}, {at}{length}"))
    });
    let painter = ui.painter_at(rect);
    draw::backdrop(&painter, &response, false, palette);
    mark(&painter, pos2(rect.left() + 14.0, rect.center().y), event, palette);
    let column = |from: f32, width: f32| rect.with_min_x(rect.left() + from).with_max_x(rect.left() + from + width);
    let host_width = (rect.width() * 0.22).clamp(110.0, 210.0);
    draw::text(&painter, column(30.0, 104.0), Align2::LEFT_CENTER, at, regular(BODY), palette.muted);
    draw::text(&painter, column(142.0, host_width), Align2::LEFT_CENTER, host, bold(BODY), palette.ink);
    let rest = rect.with_min_x(rect.left() + 154.0 + host_width).with_max_x(rect.right() - 8.0);
    // Kéo dài bao lâu thì đứng ngay sau sự việc. Chật quá thì cắt bớt phần kể, vì rê chuột là đọc được cả câu.
    let color = if event.last.is_none() { palette.ink } else { palette.muted };
    let length = length.map(|length| painter.layout_no_wrap(length, regular(BODY), color));
    let room = length.as_ref().map_or(0.0, |length| length.size().x + 12.0);
    let told = draw::text(&painter, rest.with_max_x(rest.max.x - room), Align2::LEFT_CENTER, &what, regular(BODY), palette.ink);
    if let Some(length) = length {
        painter.galley(pos2(told.right() + 12.0, rest.center().y - length.size().y / 2.0), length, color);
    }
    response.on_hover_text(what).clicked()
}

/// Mỗi loại một hình và một màu, cùng nghĩa với màu trên đồ thị. Hình đặc là đang xảy ra, hình rỗng là đã hết.
fn mark(painter: &Painter, center: Pos2, event: &EventRow, palette: &Palette) {
    let paint = |color: Color32| if event.last.is_none() { (color, Stroke::NONE) } else { (Color32::TRANSPARENT, Stroke::new(1.5, color)) };
    match event.topic {
        Topic::Route => draw::diamond(painter, center, 5.0, palette.detour, Stroke::NONE),
        Topic::Ping | Topic::Port(_) => {
            let (fill, stroke) = paint(palette.loss);
            painter.rect(Rect::from_center_size(center, vec2(10.0, 10.0)), 2.0, fill, stroke, StrokeKind::Inside);
        }
        Topic::Loss => {
            let (fill, stroke) = paint(palette.loss);
            painter.circle(center, 4.5, fill, stroke);
        }
        Topic::Slow => {
            let (fill, stroke) = paint(palette.latency);
            let corners = [vec2(0.0, -5.0), vec2(5.0, 4.0), vec2(-5.0, 4.0)].map(|corner| center + corner);
            painter.add(Shape::convex_polygon(corners.to_vec(), fill, stroke));
        }
    }
}

/// Cái chuông, vẽ vừa ô vuông.
pub fn bell(painter: &Painter, square: Rect, palette: &Palette) {
    let at = |x: f32, y: f32| pos2(square.left() + x * square.width(), square.top() + y * square.height());
    let body = [
        (0.06, 0.76),
        (0.2, 0.58),
        (0.2, 0.38),
        (0.28, 0.19),
        (0.42, 0.08),
        (0.58, 0.08),
        (0.72, 0.19),
        (0.8, 0.38),
        (0.8, 0.58),
        (0.94, 0.76),
    ];
    painter.add(Shape::closed_line(body.map(|(x, y)| at(x, y)).to_vec(), Stroke::new(1.5, palette.latency)));
    painter.line_segment([at(0.38, 0.96), at(0.62, 0.96)], Stroke::new(1.8, palette.latency));
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn length_of_an_event_is_told() {
        let event = |topic, last, cut| EventRow { id: 1, target: 1, topic, first: 10_000, last, cut, detail: String::new() };
        let told = |event: EventRow| event.length(400_000);
        assert_eq!(told(event(Topic::Ping, None, false)).unwrap(), "đang xảy ra, đã 6 phút 30 giây");
        assert_eq!(told(event(Topic::Ping, Some(105_000), false)).unwrap(), "kéo dài 1 phút 35 giây");
        assert_eq!(told(event(Topic::Slow, Some(105_000), true)).unwrap(), "ít nhất 1 phút 35 giây");
        assert_eq!(told(event(Topic::Route, Some(10_000), false)), None);
        assert_eq!(event(Topic::Ping, None, false).length(0).unwrap(), "đang xảy ra, đã 0 giây", "đồng hồ bị chỉnh lùi");
    }

    #[test]
    fn table_fits_the_smallest_window() {
        // Cửa sổ rộng 900, trừ cột bên trái 268 và hai lề.
        const { assert!(Columns::LEAST <= 900.0 - 268.0 - 32.0) };
        for width in [Columns::LEAST, 700.0, 1400.0] {
            let columns = Columns::fit(Rangef::new(10.0, 10.0 + width));
            assert!((columns.ports.max - (10.0 + width - Columns::MARGIN)).abs() < 0.01, "{width}");
            assert!(columns.ports.span() >= Columns::LEAST_PORTS - 0.01 && columns.host.span() >= Columns::LEAST_HOST - 8.01, "{width}");
        }
    }
}
