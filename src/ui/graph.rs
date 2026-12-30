//! Đồ thị của một hop hoặc của đích: gọi tên thế nào, lấy số đo ở đâu, và những nút nhỏ trên tiêu đề của nó.

use super::draw;
use super::hops::{Names, name};
use super::theme::{Palette, SMALL, bold, palette, regular};
use crate::format::capitalized;
use crate::model::Millis;
use crate::route::Route;
use crate::stats::{Bucket, Series};
use crate::store::RouteRow;
use crate::{tr, trf};
use egui::{
    Align, Atoms, Button, Color32, FontId, Label, Layout, Pos2, Rect, Response, RichText, Role, ScrollArea, Sense, Shape, Stroke,
    StrokeKind, Ui, WidgetInfo, pos2, vec2,
};
use std::ops::Range;

/// Đồ thị vẽ số đo của ai. Đích đứng riêng, vì đổi đường thì đích có thể sang số thứ tự khác.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub enum Subject {
    /// 0 là hop 1.
    Hop(usize),
    Destination,
}

impl Subject {
    /// Hop thứ `index` của đường này, tính từ 0.
    pub fn of(route: &Route, index: usize) -> Self {
        if route.reached && index + 1 == route.hops.len() { Self::Destination } else { Self::Hop(index) }
    }

    /// Mọi hop của đường; đích luôn có mặt, kể cả khi nó không trả lời.
    pub fn all(route: &Route) -> impl Iterator<Item = Self> {
        (0..route.hops.len()).map(|index| Self::of(route, index)).chain((!route.reached).then_some(Self::Destination))
    }

    fn index(self, route: &Route) -> Option<usize> {
        match self {
            Self::Hop(index) => Some(index),
            Self::Destination => route.reached.then(|| route.hops.len() - 1),
        }
    }

    /// Số để phân biệt đồ thị này với đồ thị khác của cùng một đích.
    pub fn key(self) -> usize {
        match self {
            Self::Hop(index) => index,
            Self::Destination => usize::MAX,
        }
    }

    /// Ví dụ `hop 8, đích`.
    pub fn name(self, route: &Route) -> String {
        match (self, self.index(route)) {
            (Self::Hop(index), _) => format!("hop {}", index + 1),
            (Self::Destination, Some(index)) => trf!("hop {}, đích", "hop {}, target", index + 1),
            (Self::Destination, None) => tr!("đích", "target").into(),
        }
    }

    /// Địa chỉ và tên máy.
    pub fn detail(self, route: &Route, names: &Names) -> String {
        let hop = self.index(route).map(|index| route.hops.get(index).map(|hop| hop.addr));
        match hop {
            None => tr!("không trả lời ping", "does not answer pings").into(),
            Some(None) => tr!("không có trong đường đang dùng", "not on the current route").into(),
            Some(Some(None)) => tr!("không trả lời", "no reply").into(),
            Some(Some(Some(addr))) => name(names, Some(addr)).map_or(addr.to_string(), |name| format!("{addr}  {name}")),
        }
    }

    pub fn buckets(self, series: &Series) -> &[Bucket] {
        match self {
            // Đích có dải số đo riêng, theo nó kể cả khi nó từng nằm ở hop khác.
            Self::Destination => &series.destination,
            Self::Hop(index) => series.hops.get(index).map_or(&[], Vec::as_slice),
        }
    }
}

/// Mã và thời điểm của các lần đổi đường trong một khoảng.
pub fn changes(routes: &[RouteRow], range: &Range<Millis>) -> Vec<(i64, Millis)> {
    routes.iter().filter(|route| !route.baseline && range.contains(&route.first)).map(|route| (route.id, route.first)).collect()
}

/// Đặt nền cho những gì `add` vẽ, để các vạch dọc phía sau không chạy xuyên qua chữ.
pub fn plate<R>(ui: &mut Ui, add: impl FnOnce(&mut Ui) -> R) -> R {
    let plate = ui.painter().add(Shape::Noop);
    let inner = ui.scope(add);
    let rect = inner.response.rect.expand2(vec2(4.0, 0.0));
    ui.painter().set(plate, Shape::rect_filled(rect, 0.0, palette(ui).surface));
    inner.inner
}

/// Nút nhỏ không viền, chỉ hiện nền khi rê chuột tới. `before` và `after` là chỗ chừa hai bên cho hình vẽ.
fn quiet_button(ui: &mut Ui, text: &str, font: FontId, color: Color32, [before, after]: [f32; 2]) -> (Rect, Response) {
    const PAD: f32 = 5.0;
    let galley = ui.painter().layout_no_wrap(text.to_owned(), font, color);
    let size = vec2(galley.size().x + before + after + 2.0 * PAD, 20.0);
    let (rect, response) = ui.allocate_exact_size(size, Sense::click());
    let palette = palette(ui);
    if response.hovered() {
        ui.painter().rect_filled(rect, 4.0, palette.hover);
    }
    if response.has_focus() {
        ui.painter().rect_stroke(rect, 4.0, Stroke::new(1.5, palette.latency), StrokeKind::Inside);
    }
    ui.painter().galley(pos2(rect.left() + PAD + before, rect.center().y - galley.size().y / 2.0), galley, color);
    (rect.shrink2(vec2(PAD, 0.0)), response)
}

/// Tên bấm được, mở ra một danh sách để chọn. `label` là tên đọc lên.
pub fn menu<R>(ui: &mut Ui, text: &str, label: &str, add: impl FnOnce(&mut Ui) -> R) -> Option<R> {
    let ink = palette(ui).ink;
    let (inside, response) = quiet_button(ui, text, bold(SMALL), ink, [0.0, 14.0]);
    response.widget_info(|| WidgetInfo::labeled(Role::Button, true, label));
    let tip = pos2(inside.right() - 4.0, inside.center().y + 2.0);
    ui.painter().add(Shape::line(vec![tip + vec2(-3.5, -3.5), tip, tip + vec2(3.5, -3.5)], Stroke::new(1.5, palette(ui).muted)));
    let list = |ui: &mut Ui| ScrollArea::vertical().max_height(360.0).show(ui, add).inner;
    egui::Popup::menu(&response).show(list).map(|shown| shown.inner)
}

/// Một dòng trong danh sách của [`menu`]: tên, rồi phần nói thêm bằng chữ mờ.
pub fn choice(ui: &mut Ui, name: &str, detail: &str, is_chosen: bool, is_free: bool) -> bool {
    let mut text = Atoms::new(name);
    if !detail.is_empty() {
        text.push_right(RichText::new(detail).weak());
    }
    ui.add_enabled(is_free, Button::selectable(is_chosen, text).min_size(vec2(220.0, 0.0))).clicked()
}

/// Danh sách hop để chọn. Hop đang có đồ thị khác vẽ rồi (`is_taken`) thì không chọn được.
pub fn hops(ui: &mut Ui, route: &Route, names: &Names, current: Subject, is_taken: impl Fn(Subject) -> bool) -> Option<Subject> {
    let mut chosen = None;
    for subject in Subject::all(route) {
        let name = capitalized(&subject.name(route));
        if choice(ui, &name, &subject.detail(route, names), subject == current, subject == current || !is_taken(subject)) {
            chosen = Some(subject);
        }
    }
    chosen
}

/// Bật tắt các vạch đổi đường của một đồ thị.
pub fn changes_switch(ui: &mut Ui, name: &str, shows: &mut bool) {
    let palette = palette(ui);
    let color = if *shows { palette.ink } else { palette.muted };
    let (inside, response) = quiet_button(ui, tr!("Đổi đường", "Route changes"), regular(SMALL), color, [14.0, 0.0]);
    let diamond = pos2(inside.left() + 4.5, inside.center().y);
    let (fill, border) = if *shows { (palette.detour, Stroke::NONE) } else { (Color32::TRANSPARENT, Stroke::new(1.2, palette.muted)) };
    draw::diamond(ui.painter(), diamond, 4.5, fill, border);
    if !*shows {
        strike(ui, inside, palette);
    }
    response.widget_info(|| {
        WidgetInfo::selected(Role::CheckBox, true, *shows, trf!("Vạch đổi đường của {name}", "Route change marks of {name}"))
    });
    let hint = if *shows {
        tr!("Bấm để ẩn các vạch đổi đường trên đồ thị này", "Click to hide the route change marks on this graph")
    } else {
        tr!("Bấm để hiện các vạch đổi đường trên đồ thị này", "Click to show the route change marks on this graph")
    };
    if response.on_hover_text(hint).clicked() {
        *shows = !*shows;
    }
}

/// Gạch ngang phần chữ, để thấy ngay là đang ẩn mà không phải phân biệt màu.
fn strike(ui: &Ui, inside: Rect, palette: &Palette) {
    let line = [Pos2::new(inside.left() + 14.0, inside.center().y + 0.5), Pos2::new(inside.right(), inside.center().y + 0.5)];
    ui.painter().line_segment(line, Stroke::new(1.0, palette.muted));
}

/// Tiêu đề: `right` nằm sát mép phải, `left` được phần còn lại.
pub fn title(ui: &mut Ui, right: impl FnOnce(&mut Ui), left: impl FnOnce(&mut Ui)) {
    ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
        plate(ui, right);
        ui.with_layout(Layout::left_to_right(Align::Center), |ui| plate(ui, left));
    });
}

/// Phần chữ mờ trên tiêu đề, dài quá thì cắt bớt.
pub fn note(ui: &mut Ui, text: &str) {
    ui.add(Label::new(RichText::new(text).small().weak()).truncate());
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::route::testing::{ip, round, route};

    #[test]
    fn subjects_are_named_after_their_place() {
        let (path, silent) = (route("1 * D"), route("1 2"));
        let names = Names::from([(ip(1), Some("cong.nha".into())), (ip(2), None)]);
        let told = |subject: Subject, route: &Route| (subject.name(route), subject.detail(route, &names));
        let tell = |name: &str, detail: &str| (name.to_owned(), detail.to_owned());
        assert_eq!(told(Subject::Hop(0), &path), tell("hop 1", "10.0.0.1  cong.nha"));
        assert_eq!(told(Subject::Hop(1), &path), tell("hop 2", "không trả lời"));
        assert_eq!(told(Subject::Destination, &path), tell("hop 3, đích", "9.9.9.9"));
        assert_eq!(told(Subject::Hop(7), &path), tell("hop 8", "không có trong đường đang dùng"));
        assert_eq!(told(Subject::Hop(1), &silent), tell("hop 2", "10.0.0.2"));
        assert_eq!(told(Subject::Destination, &silent), tell("đích", "không trả lời ping"));
        assert_eq!(Subject::all(&path).collect::<Vec<_>>(), [Subject::Hop(0), Subject::Hop(1), Subject::Destination]);
        assert_eq!(Subject::all(&silent).last(), Some(Subject::Destination), "đích không trả lời vẫn chọn được");
    }

    #[test]
    fn destination_is_followed_across_routes() {
        let mut series = Series::new(0, 2000, 2);
        series.add(&round(0, "1 D"));
        series.add(&round(1000, "1 7 D"));
        let sent = |subject: Subject| subject.buckets(&series).iter().map(|bucket| bucket.sent).collect::<Vec<_>>();
        assert_eq!(sent(Subject::Destination), [1, 1]);
        assert_eq!(sent(Subject::Hop(2)), [0, 1]);
        assert!(sent(Subject::Hop(9)).is_empty());
    }

    #[test]
    fn first_route_is_not_a_change() {
        let row = |id, first, baseline| RouteRow { id, first, last: first, baseline, route: route("1 D") };
        let routes = [row(1, 100, true), row(2, 200, false), row(3, 300, false), row(4, 400, false)];
        assert_eq!(changes(&routes, &(0..400)), [(2, 200), (3, 300)]);
    }
}
