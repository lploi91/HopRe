//! Cột bên trái: thêm đích và danh sách các đích đang theo dõi.

use super::theme::{BODY, Palette, SMALL, bold, palette, regular};
use super::{draw, timeline};
use crate::format::{self, MINUTE};
use crate::model::{HopResult, Millis, Port};
use crate::monitor::{Monitor, PortState, State, Target};
use crate::net::port::Outcome;
use crate::net::resolve::Family;
use crate::stats::Series;
use egui::{
    Align2, Button, Frame, Key, Label, Margin, Painter, Rect, Response, RichText, Role, ScrollArea, Sense, Shape, Stroke, TextEdit, Ui,
    WidgetInfo, pos2, vec2,
};

/// Tình trạng xét trên chừng này vòng gần nhất.
const LATEST: usize = 20;
/// Đích im lặng chừng này vòng liền thì coi là mất kết nối.
const DOWN_ROUNDS: usize = 3;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Health<'a> {
    Paused,
    /// Máy này không gửi được gói, kèm lý do.
    Stuck(&'a str),
    Starting,
    Good,
    /// Mất `lost` trong `sent` gói gần nhất.
    Lossy {
        lost: usize,
        sent: usize,
    },
    /// Đích vốn có trả lời nhưng nay im hẳn. `since` là vòng đầu tiên bị mất, nếu còn trong bộ nhớ.
    Down {
        since: Option<Millis>,
    },
    /// Đích không trả lời ping dù các router trên đường vẫn trả lời.
    Mute,
}

pub fn health(target: &Target, now: Millis) -> Health<'_> {
    if target.row.paused {
        return Health::Paused;
    }
    if let Some(reason) = &target.problem {
        return Health::Stuck(reason);
    }
    let oldest = now - Millis::from(target.row.interval_ms) * (LATEST as Millis + 5);
    let latest = || target.recent.iter().rev().take(LATEST).take_while(|round| round.at > oldest);
    let sent = latest().count();
    let lost = latest().filter(|round| round.destination_rtt().is_none()).count();
    if sent == 0 {
        return Health::Starting;
    }
    if lost == 0 {
        return Health::Good;
    }
    let answered_before = target.routes.last().is_some_and(|row| row.route.reached);
    if !answered_before && latest().any(|round| round.hops.iter().any(|hop| *hop != HopResult::Lost)) {
        return Health::Mute;
    }
    if latest().take_while(|round| round.destination_rtt().is_none()).count() < DOWN_ROUNDS {
        return if answered_before { Health::Lossy { lost, sent } } else { Health::Starting };
    }
    let last_answer = target.recent.iter().rposition(|round| round.destination_rtt().is_some());
    Health::Down { since: last_answer.and_then(|index| target.recent.get(index + 1)).map(|round| round.at) }
}

/// Tình trạng của đích tính cả các cổng đang canh, kèm lời.
pub fn standing(target: &Target, now: Millis) -> (Health<'_>, String) {
    let health = health(target, now);
    let is_certain = matches!(health, Health::Paused | Health::Stuck(_) | Health::Down { .. });
    if let Some(broken) = target.ports.iter().find(|known| known.is_down).filter(|_| !is_certain) {
        return (Health::Down { since: None }, format!("{} {}", broken.port, port_words(broken)));
    }
    // Nhiều máy chủ chặn ping, khi đó cổng mới là thứ cho biết nó còn sống.
    let is_open = |known: &&PortState| port_health(known) == Health::Good;
    if let Some(open) = target.ports.iter().find(is_open).filter(|_| health == Health::Mute) {
        return (Health::Good, format!("Chặn ping, {} vẫn tốt", open.port));
    }
    let text = health.text(now);
    (health, text)
}

/// Một cổng thì vẽ cùng những hình như của đích.
pub fn port_health(known: &PortState) -> Health<'static> {
    match &known.latest {
        _ if known.is_down => Health::Down { since: None },
        Some((_, Outcome::Open { .. })) => Health::Good,
        Some(_) if !is_unclear(known) => Health::Lossy { lost: 1, sent: 1 },
        _ => Health::Starting,
    }
}

/// Cổng UDP im lặng mà chưa trả lời lần nào thì không biết là hỏng hay vốn như thế.
fn is_unclear(known: &PortState) -> bool {
    matches!((known.port, &known.latest), (Port::Udp(_), Some((_, Outcome::Silent | Outcome::Failed(_))))) && !known.answers
}

/// Lần thử gần nhất của một cổng ra sao, viết sau tên cổng.
pub fn port_words(known: &PortState) -> String {
    match (&known.latest, known.port) {
        (None, _) => "chưa thử".into(),
        (Some((_, Outcome::Open { rtt_us })), Port::Tcp(_)) => format!("nối được sau {} ms", format::ms(*rtt_us)),
        (Some((_, Outcome::Open { rtt_us })), Port::Udp(_)) => format!("trả lời sau {} ms", format::ms(*rtt_us)),
        _ if is_unclear(known) => "im lặng, không rõ có chạy không".into(),
        (Some((_, outcome)), _) => outcome.fault(),
    }
}

impl Health<'_> {
    pub fn text(&self, now: Millis) -> String {
        match self {
            Health::Paused => "Đang tạm dừng".into(),
            Health::Stuck(reason) => (*reason).to_owned(),
            Health::Starting => "Đang đo vòng đầu tiên".into(),
            Health::Good => "Ổn định".into(),
            Health::Lossy { lost, sent } => format!("Mất {lost}/{sent} gói gần nhất"),
            Health::Down { since: Some(since) } => format!("Mất kết nối {} nay", format::duration(now - since)),
            Health::Down { since: None } => "Mất kết nối".into(),
            Health::Mute => "Không trả lời ping".into(),
        }
    }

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
    let label = if troubles > 0 { format!("{name}, {troubles} việc đang xảy ra") } else { name.to_owned() };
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
    const HINT: &str = "Tên miền hoặc địa chỉ IP";
    ui.horizontal(|ui| {
        let button = 58.0;
        let width = ui.available_width() - button - ui.spacing().item_spacing.x;
        let field = ui.add(TextEdit::singleline(input).hint_text(HINT).desired_width(width).margin(vec2(8.0, 5.0)));
        field.widget_info(|| WidgetInfo::labeled(Role::TextInput, true, HINT));
        let entered = field.lost_focus() && ui.input(|input| input.key_pressed(Key::Enter));
        let clicked = ui.add_sized([button, 28.0], Button::new("Thêm")).clicked();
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
                Family::Auto => "Tên miền có cả hai loại địa chỉ thì đo qua IPv4, trừ khi mạng này chỉ có IPv6",
                Family::V4 => "Đo tên miền qua IPv4",
                Family::V6 => "Đo tên miền qua IPv6",
                Family::Both => "Thêm hai đích, một qua IPv4 và một qua IPv6, để so sánh",
            });
        }
    });
    for host in &state.adding {
        ui.label(RichText::new(format!("Đang tìm địa chỉ của {host}…")).small().weak());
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
    let label = format!("{}, {status}, {latency}, {changes} lần đổi đường", target.row.name());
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
            ui.label(format!("{changes} lần đổi đường đã ghi lại"));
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

#[cfg(test)]
mod tests {
    use super::*;
    use crate::route::testing::{DEST, round, route};
    use crate::store::{RouteRow, TargetRow};
    use std::sync::Arc;

    const NOW: Millis = 1_000_000_000;

    /// Các vòng cách nhau 2,5 giây, vòng cuối cách `NOW` 1 giây.
    fn target(path: &str, rounds: &[&str]) -> Target {
        let row = TargetRow { id: 1, host: "a".into(), addr: DEST, interval_ms: 2500, paused: false };
        let start = NOW - 1000 - 2500 * (rounds.len() as Millis - 1);
        let recent = rounds.iter().enumerate().map(|(i, text)| Arc::new(round(start + i as Millis * 2500, text))).collect();
        let routes = vec![RouteRow { id: 1, first: start, last: NOW, baseline: true, route: route(path) }];
        Target { row, recent, routes, rules: Default::default(), ports: Vec::new(), problem: None }
    }

    #[test]
    fn steady_target_is_good() {
        assert_eq!(health(&target("1 D", &["1 D"; 5]), NOW), Health::Good);
        assert_eq!(health(&target("1 * D", &["1 * D"; 5]), NOW), Health::Good, "hop giữa im lặng không sao");
    }

    #[test]
    fn recent_loss_is_counted() {
        let mut rounds = vec!["1 D"; 40];
        (rounds[5], rounds[30], rounds[35]) = ("1 *", "1 *", "1 *");
        assert_eq!(health(&target("1 D", &rounds), NOW), Health::Lossy { lost: 2, sent: 20 }, "chỉ xét 20 vòng cuối");
    }

    #[test]
    fn silence_after_answers_is_down() {
        let two = [&["1 D"; 5][..], &["1 *"; 2]].concat();
        assert_eq!(health(&target("1 D", &two), NOW), Health::Lossy { lost: 2, sent: 7 });
        let three = [&["1 D"; 5][..], &["1 *"; 3]].concat();
        assert_eq!(health(&target("1 D", &three), NOW), Health::Down { since: Some(NOW - 1000 - 2 * 2500) });
        assert_eq!(health(&target("1 D", &["* *"; 30]), NOW), Health::Down { since: None });
    }

    #[test]
    fn target_that_never_answers_is_mute() {
        assert_eq!(health(&target("1 2", &["1 2"; 30]), NOW), Health::Mute);
    }

    #[test]
    fn old_rounds_say_nothing_about_now() {
        let old = target("1 D", &["1 D"; 5]);
        assert_eq!(health(&old, NOW + 10 * 60_000), Health::Starting);
        assert_eq!(health(&target("", &[]), NOW), Health::Starting);
    }

    fn port(port: Port, latest: Option<Outcome>, is_down: bool, answers: bool) -> PortState {
        PortState { port, latest: latest.map(|outcome| (NOW, outcome)), is_down, answers }
    }

    #[test]
    fn broken_port_is_the_news_of_a_good_target() {
        let mut target = target("1 D", &["1 D"; 5]);
        target.ports = vec![port(Port::Tcp(80), Some(Outcome::Open { rtt_us: 900 }), false, true)];
        assert_eq!(standing(&target, NOW), (Health::Good, "Ổn định".into()));
        target.ports.push(port(Port::Tcp(443), Some(Outcome::Refused), true, false));
        assert_eq!(standing(&target, NOW), (Health::Down { since: None }, "TCP 443 bị từ chối".into()));
        target.row.paused = true;
        assert_eq!(standing(&target, NOW).0, Health::Paused);
    }

    #[test]
    fn open_port_speaks_for_a_target_that_blocks_ping() {
        let mut target = target("1 2", &["1 2"; 30]);
        target.ports = vec![port(Port::Udp(53), Some(Outcome::Silent), false, false)];
        assert_eq!(standing(&target, NOW).0, Health::Mute);
        target.ports.push(port(Port::Tcp(443), Some(Outcome::Open { rtt_us: 900 }), false, true));
        assert_eq!(standing(&target, NOW), (Health::Good, "Chặn ping, TCP 443 vẫn tốt".into()));
    }

    #[test]
    fn ports_are_described() {
        let (tcp, udp, open) = (Port::Tcp(443), Port::Udp(53), Some(Outcome::Open { rtt_us: 12_300 }));
        let told = |port: PortState| (port_words(&port), port_health(&port));
        let unclear = ("im lặng, không rõ có chạy không".to_owned(), Health::Starting);
        assert_eq!(told(port(tcp, None, false, false)), ("chưa thử".into(), Health::Starting));
        assert_eq!(told(port(tcp, Some(Outcome::Refused), true, false)), ("bị từ chối".into(), Health::Down { since: None }));
        assert_eq!(told(port(tcp, open.clone(), false, true)), ("nối được sau 12,3 ms".into(), Health::Good));
        assert_eq!(told(port(udp, open, false, true)), ("trả lời sau 12,3 ms".into(), Health::Good));
        assert_eq!(told(port(udp, Some(Outcome::Silent), false, false)), unclear);
        assert_eq!(told(port(udp, Some(Outcome::Failed("x".into())), false, false)), unclear);
        assert_eq!(told(port(udp, Some(Outcome::Silent), true, true)), ("không trả lời".into(), Health::Down { since: None }));
        assert_eq!(told(port(tcp, Some(Outcome::Silent), false, false)).1, Health::Lossy { lost: 1, sent: 1 }, "mới hỏng một lần");
    }

    #[test]
    fn paused_and_stuck_come_first() {
        let mut target = target("1 D", &["* *"; 5]);
        target.problem = Some("mất mạng".into());
        assert_eq!(health(&target, NOW), Health::Stuck("mất mạng"));
        target.row.paused = true;
        assert_eq!(health(&target, NOW), Health::Paused);
    }
}
