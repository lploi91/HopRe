//! Đồ thị theo thời gian: mỗi hop hoặc mỗi đích một dải, chung trục thời gian và chung thang độ trễ.

use super::draw;
use super::theme::{BODY, Palette, SMALL, bold, palette, regular};
use crate::format::{self, Scale};
use crate::history::Window;
use crate::model::Millis;
use crate::stats::Bucket;
use crate::{tr, trf};
use egui::emath::GuiRounding as _;
use egui::{
    Align, Align2, Color32, CursorIcon, Layout, Mesh, Painter, Pos2, Rangef, Rect, RichText, Role, ScrollArea, Sense, Shape, Stroke,
    StrokeKind, Ui, UiBuilder, WidgetInfo, pos2, vec2,
};
use std::ops::Range;

/// Đổi qua lại giữa thời điểm và hoành độ.
#[derive(Clone, Copy, Debug)]
pub struct Axis {
    pub left: f32,
    pub right: f32,
    pub from: Millis,
    pub to: Millis,
}

impl Axis {
    pub fn x(&self, at: Millis) -> f32 {
        self.left + ((at - self.from) as f64 / (self.to - self.from) as f64) as f32 * (self.right - self.left)
    }

    pub fn at(&self, x: f32) -> Millis {
        self.from + (f64::from((x - self.left) / (self.right - self.left)) * (self.to - self.from) as f64).round() as Millis
    }

    fn shows(&self, at: Millis) -> bool {
        (self.from..self.to).contains(&at)
    }
}

/// Các đoạn liền nhau của đường đồ thị, tính theo chỉ số đoạn thời gian. Đường bị ngắt ở chỗ mất gói
/// hoàn toàn và ở chỗ quá `most_gap` đoạn không có số đo, vì nối qua đó là vẽ ra thứ không hề đo được.
pub fn runs(buckets: &[Bucket], most_gap: usize) -> Vec<Vec<usize>> {
    let mut runs: Vec<Vec<usize>> = Vec::new();
    let mut previous = None;
    for (index, bucket) in buckets.iter().enumerate().filter(|(_, bucket)| bucket.sent > 0) {
        if bucket.avg_us().is_none() {
            previous = None;
            continue;
        }
        match runs.last_mut() {
            Some(run) if previous.is_some_and(|previous| index - previous <= most_gap) => run.push(index),
            _ => runs.push(vec![index]),
        }
        previous = Some(index);
    }
    runs
}

/// Đầu trên của thang độ trễ, tính bằng ms. Vài lần trễ vọt lên thì để chúng vượt ra ngoài thang,
/// còn hơn làm phần còn lại bẹp xuống đáy.
pub fn comfortable_top(averages: impl Iterator<Item = f32>) -> f32 {
    let mut sorted: Vec<f32> = averages.collect();
    sorted.sort_by(f32::total_cmp);
    let Some(&highest) = sorted.last() else { return 0.0 };
    let usual = sorted[(sorted.len() - 1) * 95 / 100];
    if highest > 3.0 * usual { 1.5 * usual } else { highest }
}

/// Một dải của đồ thị.
pub struct Strip<'a> {
    /// Phân biệt các dải với nhau, kể cả khi thứ tự của chúng đổi.
    pub key: usize,
    /// Ví dụ `hop 8, đích`.
    pub name: String,
    /// `buckets` chia khoảng này. Có thể lệch với trục thời gian, trong lúc đợi đọc xong khoảng mới.
    pub window: Window,
    pub buckets: &'a [Bucket],
    /// Các số đo cách nhau chừng này, để biết lâu bao nhiêu thì coi là bị gián đoạn.
    pub interval: Millis,
    /// Mã và thời điểm của các lần đổi đường, cũ trước.
    pub changes: Vec<(i64, Millis)>,
    pub shows_changes: bool,
}

impl Strip<'_> {
    fn most_gap(&self) -> usize {
        (3 * self.interval / self.window.step() + 1) as usize
    }

    /// Giữa đoạn thứ `index`.
    fn middle(&self, index: usize) -> Millis {
        let step = self.window.step();
        self.window.from + index as Millis * step + step / 2
    }

    /// Đoạn có số đo nằm gần `at` nhất.
    fn nearest(&self, at: Millis) -> Option<usize> {
        let (pointed, reach) = ((at - self.window.from).div_euclid(self.window.step()), self.most_gap() as Millis);
        let near = (pointed - reach).max(0) as usize..(pointed + reach + 1).clamp(0, self.buckets.len() as Millis) as usize;
        near.filter(|index| self.buckets[*index].sent > 0).min_by_key(|index| (*index as Millis).abs_diff(pointed))
    }

    /// Những lần đổi đường được vẽ trong khoảng của trục.
    fn shown_changes(&self, axis: Axis) -> impl Iterator<Item = (i64, Millis)> {
        self.changes.iter().copied().filter(move |(_, at)| self.shows_changes && axis.shows(*at))
    }
}

/// Cách ghi giờ cạnh hình thoi.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Stamp {
    /// So với hiện tại, như `hôm qua 14:02`.
    Relative,
    /// Xem lại lúc nào cũng đúng.
    Exact { with_day: bool },
}

pub struct Timeline<'a> {
    pub range: Range<Millis>,
    pub stamp: Stamp,
    pub strips: Vec<Strip<'a>>,
    /// Mọi dải cùng một đích, nên hình thoi đổi đường nằm chung ở hàng trên cùng. Nếu không thì mỗi dải tự có hình thoi.
    pub same_target: bool,
    /// Lần đổi đường đang được so sánh.
    pub picked: Option<i64>,
    /// Hai mốc A và B, khi đang so sánh hai thời điểm tự chọn.
    pub marks: Option<(Millis, Millis)>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Event {
    OpenChange(i64),
    MoveMarks(Millis, Millis),
}

const GUTTER: f32 = 52.0;
const MARGIN: f32 = 12.0;
const RULER: f32 = 22.0;
const AXIS: f32 = 20.0;
const TITLE: f32 = 22.0;
const LOSS: f32 = 11.0;
const GAP: f32 = 7.0;
const LEAST_STRIP: f32 = 88.0;

/// Chiều cao tối thiểu để [`show`] vẽ được các dải của một đích. Từ dải thứ ba trở đi thì phải cuộn mới thấy.
pub fn least_height(strips: usize) -> f32 {
    RULER + AXIS + LEAST_STRIP * strips.clamp(1, 2) as f32
}

/// Chiều cao để `strips` dải đều hiện đủ, mỗi dải cao `each`.
pub fn height(same_target: bool, strips: usize, each: f32) -> f32 {
    (if same_target { RULER } else { 0.0 }) + AXIS + each * strips as f32
}

/// `title` vẽ tiêu đề của dải theo thứ tự trong `timeline.strips`, trong một hàng ngang.
pub fn show(ui: &mut Ui, timeline: &Timeline, now: Millis, mut title: impl FnMut(&mut Ui, usize)) -> Option<Event> {
    let palette = palette(ui);
    let whole = ui.available_rect_before_wrap();
    let axis = Axis { left: whole.left() + GUTTER, right: whole.right() - MARGIN, from: timeline.range.start, to: timeline.range.end };
    ui.spacing_mut().item_spacing.y = 0.0;
    let ruler_height = if timeline.same_target { RULER } else { 0.0 };
    let (ruler, _) = ui.allocate_exact_size(vec2(whole.width(), ruler_height), Sense::hover());
    let body = Rect::from_min_max(ruler.left_bottom(), whole.right_bottom() - vec2(0.0, AXIS));

    let averages = timeline.strips.iter().flat_map(|strip| strip.buckets).filter_map(Bucket::avg_us);
    let scale = Scale::covering(comfortable_top(averages.map(|us| us as f32 / 1000.0)));
    let ticks = format::time_ticks(axis.from, axis.to, ((axis.right - axis.left) / 90.0) as usize);
    let hovered = ui.rect_contains_pointer(body).then(|| ui.input(|input| input.pointer.hover_pos())).flatten();

    let mut event = None;
    // egui làm tròn chỗ của từng dải. Tròn lên thì các dải dài hơn khung một chút, và thanh cuộn hiện ra vô cớ.
    let strip_height = (body.height() / timeline.strips.len().max(1) as f32).floor_ui().max(LEAST_STRIP);
    let strips = ScrollArea::vertical().id_salt("các dải").max_height(body.height()).auto_shrink(false).show(ui, |ui| {
        let top = ui.cursor().top();
        // Tiêu đề có nút bấm, nên ở đó không hiện số đo che mất nút.
        let pointer = hovered.filter(|spot| axis.x_range().contains(spot.x) && (spot.y - top).rem_euclid(strip_height) > TITLE);
        let focus = pointer.and_then(|spot| focus(&timeline.strips, axis.at(spot.x)));
        for (index, strip) in timeline.strips.iter().enumerate() {
            let (rect, response) = ui.allocate_exact_size(vec2(whole.width(), strip_height), Sense::hover());
            response.widget_info(|| WidgetInfo::labeled(Role::Image, true, describe(strip, axis)));
            let drawing = Drawing { painter: &ui.painter_at(rect), rect, axis, scale, palette };
            drawing.strip(strip, timeline, &ticks, focus);
            ui.push_id(strip.key, |ui| {
                let row = Rect::from_x_y_ranges(axis.x_range(), rect.top()..=rect.top() + TITLE);
                let layout = Layout::left_to_right(Align::Center);
                ui.scope_builder(UiBuilder::new().max_rect(row).layout(layout), |ui| title(ui, index));
                if !timeline.same_target {
                    let changes: Vec<_> = strip.shown_changes(axis).collect();
                    let row = Rangef::point(drawing.plot().top()).expand(7.0);
                    event = diamonds(ui, &changes, timeline.picked, axis, row, None, now).or(event);
                }
            });
        }
        pointer.zip(focus)
    });
    if timeline.strips.is_empty() {
        let text = tr!("Chưa có đồ thị nào. Bấm vào hop ở bảng trên để thêm.", "No graphs yet. Click a hop in the table above to add one.");
        ui.place(body, egui::Label::new(RichText::new(text).weak()));
    }

    let painter = ui.painter_at(whole.expand2(vec2(0.0, 4.0)));
    for (at, label) in &ticks {
        let spot = pos2(axis.x(*at), whole.bottom() - AXIS / 2.0 + 2.0);
        painter.text(spot, Align2::CENTER_CENTER, label, regular(SMALL), palette.muted);
    }
    if timeline.same_target {
        // Các dải chung một danh sách; chỉ cần một dải còn vẽ vạch thì hàng hình thoi còn có nghĩa.
        let shown = timeline.strips.iter().find(|strip| strip.shows_changes);
        let changes: Vec<_> = shown.into_iter().flat_map(|strip| strip.shown_changes(axis)).collect();
        event = diamonds(ui, &changes, timeline.picked, axis, ruler.y_range(), Some(timeline.stamp), now).or(event);
        event = marks(ui, timeline, axis, ruler, now, palette).or(event);
    }
    if let Some((pointer, focus)) = strips.inner {
        readout(ui, timeline, pointer, focus, now, palette);
    }
    event
}

/// Giữa của đoạn có số đo gần `at` nhất, xét trên mọi dải.
fn focus(strips: &[Strip], at: Millis) -> Option<Millis> {
    let nearest = strips.iter().filter_map(|strip| strip.nearest(at).map(|index| strip.middle(index)));
    nearest.min_by_key(|middle| middle.abs_diff(at))
}

impl Axis {
    fn x_range(&self) -> Rangef {
        Rangef::new(self.left, self.right)
    }
}

/// Những thứ cần để vẽ một dải.
struct Drawing<'a> {
    painter: &'a Painter,
    rect: Rect,
    axis: Axis,
    scale: Scale,
    palette: &'a Palette,
}

impl Drawing<'_> {
    /// Chỗ vẽ độ trễ.
    fn plot(&self) -> Rect {
        Rect::from_x_y_ranges(self.axis.x_range(), self.rect.top() + TITLE + 2.0..=self.rect.bottom() - GAP - LOSS - 3.0)
    }

    fn strip(&self, strip: &Strip, timeline: &Timeline, ticks: &[(Millis, String)], focus: Option<Millis>) {
        let Self { painter, rect, axis, scale, palette } = *self;
        let (across, plot) = (axis.x_range(), self.plot());
        let lane = Rect::from_x_y_ranges(across, plot.bottom() + 3.0..=plot.bottom() + 3.0 + LOSS);
        let hairline = Stroke::new(1.0, palette.line);

        for (at, _) in ticks {
            painter.vline(axis.x(*at), plot.top()..=lane.bottom(), hairline);
        }
        for (value, _) in scale.ticks() {
            painter.hline(across, self.y(&plot, value), hairline);
        }
        for (value, label) in scale.labels(plot.height(), 15.0) {
            painter.text(pos2(axis.left - 7.0, self.y(&plot, value)), Align2::RIGHT_CENTER, label, regular(SMALL), palette.muted);
        }
        painter.hline(across, lane.bottom(), hairline);

        let inside = painter.with_clip_rect(plot.expand2(vec2(2.0, 1.0)).intersect(painter.clip_rect()));
        for run in runs(strip.buckets, strip.most_gap()) {
            self.line(&inside, &plot, strip, &run);
        }
        self.losses(&lane, strip);

        // Vạch nối liền với hình thoi: ở hàng trên cùng của cả đồ thị, hoặc ngay mép trên của dải.
        let top = if timeline.same_target { rect.top() } else { plot.top() };
        for (id, at) in strip.shown_changes(axis) {
            let width = if timeline.picked == Some(id) { 2.0 } else { 1.0 };
            painter.vline(axis.x(at), top..=lane.bottom(), Stroke::new(width, palette.detour));
        }
        for at in timeline.marks.iter().flat_map(|(a, b)| [*a, *b]).filter(|at| axis.shows(*at)) {
            painter.vline(axis.x(at), rect.top()..=lane.bottom(), Stroke::new(1.5, palette.ink));
        }

        let Some(focus) = focus else { return };
        painter.vline(axis.x(focus), plot.top()..=lane.bottom(), Stroke::new(1.0, palette.muted));
        if let Some(index) = strip.nearest(focus)
            && let Some(average) = strip.buckets[index].avg_us()
        {
            let spot = pos2(axis.x(strip.middle(index)), self.y(&plot, average as f32 / 1000.0).max(plot.top()));
            painter.circle(spot, 4.0, palette.latency, Stroke::new(2.0, palette.surface));
        }
    }

    fn y(&self, plot: &Rect, ms: f32) -> f32 {
        plot.bottom() - ms / self.scale.top * plot.height()
    }

    fn line(&self, painter: &Painter, plot: &Rect, strip: &Strip, run: &[usize]) {
        let color = self.palette.latency;
        let point = |index: usize, us: u32| pos2(self.axis.x(strip.middle(index)), self.y(plot, us as f32 / 1000.0));
        let average: Vec<Pos2> = run.iter().map(|index| point(*index, strip.buckets[*index].avg_us().unwrap_or(0))).collect();
        if let [only] = average[..] {
            painter.circle_filled(only, 1.5, color);
            return;
        }
        let floor: Vec<Pos2> = average.iter().map(|spot| pos2(spot.x, plot.bottom())).collect();
        painter.add(ribbon(&average, &floor, color.gamma_multiply(0.10)));
        let high: Vec<Pos2> = run.iter().map(|index| point(*index, strip.buckets[*index].max_us)).collect();
        let low: Vec<Pos2> = run.iter().map(|index| point(*index, strip.buckets[*index].min_us)).collect();
        painter.add(ribbon(&high, &low, color.gamma_multiply(0.22)));
        painter.add(Shape::line(average, Stroke::new(1.8, color)));
    }

    /// Vạch cao bao nhiêu là mất bấy nhiêu phần của đoạn đó; đầy dải là mất hết.
    fn losses(&self, lane: &Rect, strip: &Strip) {
        let per_ms = (self.axis.right - self.axis.left) / (self.axis.to - self.axis.from) as f32;
        let width = (strip.interval.max(strip.window.step()) as f32 * per_ms).max(2.0);
        for (index, bucket) in strip.buckets.iter().enumerate().filter(|(_, bucket)| bucket.lost > 0) {
            let height = lane.height() * (bucket.lost as f32 / bucket.sent as f32).max(0.25);
            let left = self.axis.x(strip.middle(index)) - width / 2.0;
            let bar = Rect::from_min_max(pos2(left, lane.bottom() - height), pos2(left + width, lane.bottom())).intersect(*lane);
            if bar.is_positive() {
                self.painter.rect_filled(bar, 0.0, self.palette.loss);
            }
        }
    }
}

/// Dải màu giữa hai đường gấp khúc có cùng số điểm.
fn ribbon(upper: &[Pos2], lower: &[Pos2], color: Color32) -> Shape {
    let mut mesh = Mesh::default();
    for (top, bottom) in upper.iter().zip(lower) {
        let next = mesh.vertices.len() as u32;
        mesh.colored_vertex(*top, color);
        mesh.colored_vertex(*bottom, color);
        if next > 0 {
            mesh.add_triangle(next - 2, next - 1, next);
            mesh.add_triangle(next - 1, next, next + 1);
        }
    }
    Shape::mesh(mesh)
}

/// Hình thoi bấm được ở mỗi lần đổi đường, nằm giữa hàng `row`. Có `stamp` thì ghi giờ bên cạnh, nếu đủ chỗ.
fn diamonds(
    ui: &Ui,
    changes: &[(i64, Millis)],
    picked: Option<i64>,
    axis: Axis,
    row: Rangef,
    stamp: Option<Stamp>,
    now: Millis,
) -> Option<Event> {
    let palette = palette(ui);
    let mut event = None;
    let painter = ui.painter().clone();
    let mut free_from = f32::NEG_INFINITY;
    for (index, (id, at)) in changes.iter().enumerate() {
        let center = pos2(axis.x(*at), row.center());
        let response =
            ui.interact(Rect::from_center_size(center, vec2(22.0, row.span())), ui.scope_id().with(("đổi đường", id)), Sense::click());
        let is_picked = picked == Some(*id);
        response.widget_info(|| {
            WidgetInfo::selected(
                Role::Button,
                true,
                is_picked,
                trf!("Vạch đổi đường lúc {}", "Route change mark, {}", format::moment(*at, now)),
            )
        });
        let usual = if stamp.is_some() { 6.5 } else { 5.5 };
        let radius = if is_picked || response.hovered() { usual + 1.5 } else { usual };
        let border = if is_picked || response.has_focus() { Stroke::new(1.5, palette.ink) } else { Stroke::NONE };
        if let Some(stamp) = stamp {
            painter.vline(center.x, center.y..=row.max, Stroke::new(if is_picked { 2.0 } else { 1.0 }, palette.detour));
            let next = changes.get(index + 1).map_or(axis.right + MARGIN, |(_, next)| axis.x(*next) - 10.0);
            let text = match stamp {
                Stamp::Relative => format::moment(*at, now),
                Stamp::Exact { with_day } => format::clock(*at, with_day),
            };
            let label = painter.layout_no_wrap(text, regular(SMALL), palette.muted);
            if let Some(left) = beside(center.x, label.size().x, free_from, next) {
                painter.galley(pos2(left, center.y - label.size().y / 2.0), label.clone(), palette.muted);
                free_from = left + label.size().x;
            }
            free_from = free_from.max(center.x + 10.0);
        }
        draw::diamond(&painter, center, radius, palette.detour, border);
        let hint = trf!(
            "Đổi đường lúc {}. Bấm để so sánh đường trước và sau lúc này.",
            "Route change {}. Click to compare the routes before and after.",
            format::moment(*at, now)
        );
        if response.on_hover_cursor(CursorIcon::PointingHand).on_hover_text(hint).clicked() {
            event = Some(Event::OpenChange(*id));
        }
    }
    event
}

/// Hai mốc kéo được ở hàng trên cùng.
fn marks(ui: &Ui, timeline: &Timeline, axis: Axis, ruler: Rect, now: Millis, palette: &Palette) -> Option<Event> {
    let (a, b) = timeline.marks?;
    let mut event = None;
    let painter = ui.painter();
    for (name, at) in [("A", a), ("B", b)] {
        if !axis.shows(at) {
            continue;
        }
        let plate = Rect::from_center_size(pos2(axis.x(at), ruler.center().y), vec2(20.0, 18.0));
        let response = ui.interact(plate.expand(4.0), ui.scope_id().with(("mốc", name)), Sense::drag());
        response.widget_info(|| {
            WidgetInfo::labeled(Role::Slider, true, trf!("Mốc {name}, lúc {}", "Point {name}, {}", format::moment(at, now)))
        });
        painter.vline(plate.center().x, plate.bottom()..=ruler.bottom(), Stroke::new(1.5, palette.ink));
        let border = if response.hovered() || response.dragged() { Stroke::new(2.0, palette.latency) } else { Stroke::NONE };
        painter.rect(plate, 4.0, palette.ink, border, StrokeKind::Outside);
        painter.text(plate.center(), Align2::CENTER_CENTER, name, bold(BODY), palette.surface);
        if let Some(pointer) = response.interact_pointer_pos().filter(|_| response.dragged()) {
            let moved = axis.at(pointer.x.clamp(axis.left, axis.right - 1.0)).min(now);
            event = Some(if name == "A" { Event::MoveMarks(moved, b) } else { Event::MoveMarks(a, moved) });
        }
        response.on_hover_cursor(CursorIcon::ResizeHorizontal);
    }
    event
}

/// Chỗ ghi giờ cạnh hình thoi: bên phải, hết chỗ thì sang trái. Trả về mép trái của chữ.
fn beside(center: f32, width: f32, free_from: f32, free_to: f32) -> Option<f32> {
    const GAP: f32 = 13.0;
    let (right, left) = (center + GAP, center - GAP - width);
    if right + width < free_to { Some(right) } else { (left > free_from + GAP).then_some(left) }
}

/// Bảng nhỏ cạnh con trỏ: số đo của mọi dải ở cùng một lúc.
fn readout(ui: &Ui, timeline: &Timeline, pointer: Pos2, focus: Millis, now: Millis, palette: &Palette) {
    let id = ui.scope_id().with("số đo tại con trỏ");
    let anchor = Rect::from_center_size(pointer, vec2(24.0, 24.0));
    egui::Tooltip::always_open(ui.ctx().clone(), ui.layer_id(), id, anchor).gap(8.0).show(|ui| {
        ui.label(RichText::new(format::moment(focus, now)).small().weak());
        for strip in &timeline.strips {
            let Some(bucket) = strip.nearest(focus).map(|index| &strip.buckets[index]) else { continue };
            ui.horizontal(|ui| {
                let (key, _) = ui.allocate_exact_size(vec2(12.0, 16.0), Sense::hover());
                let color = if bucket.lost > 0 { palette.loss } else { palette.latency };
                ui.painter().hline(key.x_range(), key.center().y, Stroke::new(3.0, color));
                ui.label(RichText::new(reading(bucket)).strong());
                ui.label(RichText::new(&strip.name).weak());
            });
        }
    });
}

fn reading(bucket: &Bucket) -> String {
    let loss = match (bucket.lost, bucket.sent) {
        (0, _) => String::new(),
        (lost, sent) if lost == sent => return tr!("Mất gói", "Packet lost").into(),
        (lost, sent) => trf!(", mất {lost}/{sent} gói", ", lost {lost}/{sent} packets"),
    };
    let range = if bucket.max_us > bucket.min_us {
        format!(" ({}–{})", format::ms(bucket.min_us), format::ms(bucket.max_us))
    } else {
        String::new()
    };
    format!("{} ms{range}{loss}", format::ms_or_dash(bucket.avg_us()))
}

fn describe(strip: &Strip, axis: Axis) -> String {
    let (sent, lost) = strip.buckets.iter().fold((0, 0), |(sent, lost), bucket| (sent + bucket.sent, lost + bucket.lost));
    let loss = if sent == 0 {
        tr!("chưa có số đo", "no measurements yet").into()
    } else {
        trf!("mất gói {}", "packet loss {}", format::percent(lost as f32 / sent as f32))
    };
    let changes = match strip.shown_changes(axis).count() {
        0 => String::new(),
        count => trf!(", {count} vạch đổi đường", ", route change marks: {count}"),
    };
    trf!("Đồ thị {}: {loss}{changes}", "Graph of {}: {loss}{changes}", strip.name)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn buckets(text: &str) -> Vec<Bucket> {
        let bucket = |symbol| match symbol {
            'o' => Bucket { sent: 1, lost: 0, min_us: 1, max_us: 1, sum_us: 1 },
            'x' => Bucket { sent: 1, lost: 1, ..Bucket::default() },
            '%' => Bucket { sent: 2, lost: 1, min_us: 1, max_us: 1, sum_us: 1 },
            _ => Bucket::default(),
        };
        text.chars().map(bucket).collect()
    }

    #[test]
    fn line_breaks_where_nothing_was_measured() {
        assert_eq!(runs(&buckets("o.o.o"), 2), [vec![0, 2, 4]]);
        assert_eq!(runs(&buckets("oo...oo"), 2), [vec![0, 1], vec![5, 6]]);
        assert_eq!(runs(&buckets("ooxoo"), 9), [vec![0, 1], vec![3, 4]]);
        assert_eq!(runs(&buckets("o%o"), 1), [vec![0, 1, 2]], "mất một phần thì vẫn có độ trễ để vẽ");
        assert!(runs(&buckets("..x."), 1).is_empty());
    }

    /// Dải có các đoạn dài 1 giây, đoạn đầu bắt đầu ở giây thứ `from`.
    fn strip(from: Millis, text: &str, interval: Millis) -> Strip<'static> {
        let buckets = buckets(text).leak();
        let (from, count) = (from * 1000, buckets.len());
        let window = Window { target: 1, from, to: from + count as Millis * 1000, buckets: count, stats_from: from };
        Strip { key: 0, name: "hop 1".into(), window, buckets, interval, changes: vec![(1, 2500), (2, 90_000)], shows_changes: true }
    }

    #[test]
    fn pointer_reads_the_nearest_measurement_of_each_graph() {
        let graph = strip(10, "o..o......o", 1000);
        let at = |seconds: f64| graph.nearest((seconds * 1000.0) as Millis);
        assert_eq!([at(10.2), at(11.4), at(12.4), at(13.9)], [Some(0), Some(0), Some(3), Some(3)]);
        assert_eq!(at(17.5), Some(10), "cách 3 đoạn thì vẫn còn trong tầm");
        assert_eq!([at(9.5), at(6.0), at(23.0), at(25.0)], [Some(0), Some(0), Some(10), None], "ngoài hai đầu một chút vẫn tìm được");
        assert_eq!(strip(0, "...", 1000).nearest(1000), None);
        let other = strip(10, ".o...", 1000);
        assert_eq!(focus(&[strip(10, "o....", 1000), other], 11_900), Some(11_500), "lấy số đo gần con trỏ nhất trong mọi dải");
        assert_eq!(focus(&[], 11_900), None);
    }

    #[test]
    fn only_changes_on_the_axis_are_drawn() {
        let axis = Axis { left: 0.0, right: 100.0, from: 0, to: 10_000 };
        let mut graph = strip(0, "ooo", 1000);
        assert_eq!(graph.shown_changes(axis).collect::<Vec<_>>(), [(1, 2500)]);
        assert_eq!(describe(&graph, axis), "Đồ thị hop 1: mất gói 0%, 1 vạch đổi đường");
        graph.shows_changes = false;
        assert_eq!(graph.shown_changes(axis).count(), 0);
        assert_eq!(describe(&graph, axis), "Đồ thị hop 1: mất gói 0%");
    }

    #[test]
    fn spikes_leave_the_scale_but_steps_do_not() {
        let steady = || std::iter::repeat_n(10.0, 97);
        assert_eq!(comfortable_top(steady().chain([400.0; 3])), 15.0);
        assert_eq!(comfortable_top(steady().chain([25.0; 3])), 25.0);
        assert_eq!(comfortable_top(steady().chain([400.0; 30])), 400.0, "tăng lâu thì phải thấy được");
        assert_eq!(comfortable_top(std::iter::empty()), 0.0);
    }

    #[test]
    fn times_are_written_where_there_is_room() {
        let nothing_before = f32::NEG_INFINITY;
        assert_eq!(beside(100.0, 50.0, nothing_before, 900.0), Some(113.0));
        assert_eq!(beside(880.0, 50.0, nothing_before, 900.0), Some(817.0), "lần đổi mới nhất nằm sát mép phải");
        assert_eq!(beside(880.0, 50.0, 810.0, 900.0), None, "không đè lên giờ của lần đổi trước");
    }

    #[test]
    fn axis_maps_both_ways() {
        let axis = Axis { left: 50.0, right: 250.0, from: 1000, to: 5000 };
        assert_eq!([1000, 3000, 5000].map(|at| axis.x(at)), [50.0, 150.0, 250.0]);
        assert_eq!([50.0, 150.0, 250.0].map(|x| axis.at(x)), [1000, 3000, 5000]);
    }
}
