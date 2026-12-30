//! Bảng hop: mỗi hàng một hop của đường đang xem.

use super::draw;
use super::graph::Subject;
use super::theme::{BODY, Palette, SMALL, palette, regular};
use crate::format::{self, Scale};
use crate::route::{Route, RouteHop};
use crate::stats::{HopStats, carried_loss};
use crate::{tr, trf};
use egui::{
    Align2, Painter, Pos2, Rangef, Rect, Response, RichText, Role, ScrollArea, Sense, Shape, Stroke, StrokeKind, Ui, WidgetInfo, pos2, vec2,
};
use std::collections::{BTreeSet, HashMap};
use std::net::IpAddr;

/// Tên máy theo địa chỉ. `None` là đã hỏi mà chưa có hoặc không có tên.
pub type Names = HashMap<IpAddr, Option<String>>;

pub fn name(names: &Names, addr: Option<IpAddr>) -> Option<&str> {
    names.get(&addr?)?.as_deref()
}

/// Những đồ thị đang mở của một đích.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Graphs {
    All,
    Some(BTreeSet<Subject>),
}

impl Graphs {
    pub fn only(subject: Subject) -> Self {
        Self::Some(BTreeSet::from([subject]))
    }

    pub fn has(&self, subject: Subject) -> bool {
        match self {
            Self::All => true,
            Self::Some(chosen) => chosen.contains(&subject),
        }
    }

    /// Các đồ thị cần vẽ, theo thứ tự hop. Hop không còn trong đường đang dùng thì thôi.
    pub fn shown(&self, route: &Route) -> Vec<Subject> {
        match self {
            // Đích không trả lời thì không có gì để xem, trừ khi người dùng chọn riêng nó.
            Self::All => (0..route.hops.len()).map(|index| Subject::of(route, index)).collect(),
            Self::Some(chosen) => Subject::all(route).filter(|subject| chosen.contains(subject)).collect(),
        }
    }

    pub fn toggle(&mut self, subject: Subject, route: &Route) {
        let mut chosen = self.chosen(route);
        if !chosen.remove(&subject) {
            chosen.insert(subject);
        }
        *self = Self::Some(chosen);
    }

    pub fn replace(&mut self, old: Subject, new: Subject, route: &Route) {
        let mut chosen = self.chosen(route);
        chosen.remove(&old);
        chosen.insert(new);
        *self = Self::Some(chosen);
    }

    fn chosen(&self, route: &Route) -> BTreeSet<Subject> {
        match self {
            Self::All => self.shown(route).into_iter().collect(),
            Self::Some(chosen) => chosen.clone(),
        }
    }
}

/// Một hàng của bảng.
#[derive(Clone, Debug, PartialEq)]
pub struct HopRow<'a> {
    pub hop: &'a RouteHop,
    pub stats: HopStats,
    /// Phần mất gói kéo dài tới tận đích, từ 0 tới 1.
    pub carried: f32,
    pub subject: Subject,
}

/// `stats` có thể nhiều hoặc ít hop hơn `route`, vì số đo tính cả những vòng lúc đường chưa rõ.
pub fn rows<'a>(route: &'a Route, stats: &[HopStats]) -> Vec<HopRow<'a>> {
    let mut stats = stats.to_vec();
    stats.resize(route.hops.len(), HopStats::default());
    let carried = carried_loss(&stats);
    let row = |(index, hop)| HopRow { hop, stats: stats[index], carried: carried[index], subject: Subject::of(route, index) };
    route.hops.iter().enumerate().map(row).collect()
}

/// Đầu trên của thang độ trễ trong bảng, tính bằng ms. Lấy theo mức trung bình, vì chỉ một lần
/// trễ vọt lên cũng đủ làm mọi hop khác dồn vào mép trái.
pub fn lane_top(rows: &[HopRow]) -> f32 {
    let highest = |value: fn(&HopStats) -> Option<u32>| rows.iter().filter_map(|row| value(&row.stats)).max().unwrap_or(0) as f32 / 1000.0;
    highest(|stats| stats.max_us).min(1.5 * highest(|stats| stats.avg_us))
}

const ROW: f32 = 24.0;
const HEADER: f32 = 24.0;

/// Chiều cao cần có để thấy hết `count` hàng.
pub fn height(count: usize) -> f32 {
    HEADER + ROW * count as f32
}

/// Vị trí ngang của các cột.
struct Columns {
    hop: Rangef,
    addr: Rangef,
    name: Rangef,
    loss: Rangef,
    last: Rangef,
    avg: Rangef,
    lane: Rangef,
}

impl Columns {
    /// `addr` là chỗ cần cho địa chỉ dài nhất.
    fn fit(whole: Rangef, addr: f32) -> Self {
        const FIXED: [f32; 4] = [48.0, 104.0, 74.0, 84.0];
        let [hop, loss, last, avg] = FIXED;
        let room = whole.span() - FIXED.iter().sum::<f32>();
        // Cửa sổ hẹp thì rút gọn địa chỉ chứ không lấn sang phần đồ thị.
        let addr = addr.min(room - 180.0).max(126.0);
        let flexible = (room - addr).max(0.0);
        let name = (flexible * 0.38).clamp(60.0, 260.0);
        let mut left = whole.min;
        let mut next = |width: f32| {
            left += width;
            Rangef::new(left - width, left)
        };
        let (hop, addr, name, loss, last, avg) = (next(hop), next(addr), next(name), next(loss), next(last), next(avg));
        Self { hop, addr, name, loss, last, avg, lane: Rangef::new(avg.max + 28.0, whole.max - 12.0) }
    }
}

/// Bề ngang của địa chỉ dài nhất, ít nhất là đủ cho mọi địa chỉ IPv4. Địa chỉ IPv6 dài gấp ba.
pub fn widest(ui: &Ui, addresses: impl Iterator<Item = IpAddr>) -> f32 {
    let width = |addr: IpAddr| ui.painter().layout_no_wrap(addr.to_string(), regular(BODY), palette(ui).ink).size().x;
    addresses.filter(IpAddr::is_ipv6).map(width).fold(98.0, f32::max)
}

/// Bấm vào một hàng để thêm hoặc bớt đồ thị của hop đó.
pub fn show(ui: &mut Ui, route: &Route, table: &[HopRow], names: &Names, graphs: &mut Graphs, most_height: f32) {
    let palette = palette(ui);
    let addresses = table.iter().filter_map(|row| row.hop.addr);
    // Chừa thêm chỗ cho `+1` của hop chia tải.
    let columns = Columns::fit(ui.available_rect_before_wrap().x_range(), widest(ui, addresses) + 28.0);
    let scale = Scale::covering(lane_top(table));
    let gap = std::mem::take(&mut ui.spacing_mut().item_spacing.y);
    header(ui, &columns, scale, palette);
    ScrollArea::vertical().id_salt("bảng hop").max_height(most_height - HEADER).auto_shrink([false, true]).show(ui, |ui| {
        // Vẽ nền của mọi hàng trước, để đường nối các hop không bị nền hàng dưới đè lên.
        let responses: Vec<Response> =
            table.iter().map(|_| ui.allocate_exact_size(vec2(ui.available_width(), ROW), Sense::click()).1).collect();
        for (row, response) in table.iter().zip(&responses) {
            background(ui, response, graphs.has(row.subject), palette);
        }
        connect(ui.painter(), &columns, scale, table, &responses, palette);
        for (index, (row, response)) in table.iter().zip(responses).enumerate() {
            let has_graph = graphs.has(row.subject);
            response.widget_info(|| WidgetInfo::selected(Role::Row, true, has_graph, describe(index, row, names)));
            paint(&ui.painter_at(response.rect), response.rect, &columns, scale, index, row, names, has_graph, palette);
            menu(&response, row, names);
            if response.clicked() {
                graphs.toggle(row.subject, route);
            }
            response.on_hover_ui_at_pointer(|ui| details(ui, index, row, names, has_graph));
        }
    });
    ui.spacing_mut().item_spacing.y = gap;
    ui.add_space(gap);
}

fn header(ui: &mut Ui, columns: &Columns, scale: Scale, palette: &Palette) {
    let (rect, _) = ui.allocate_exact_size(vec2(ui.available_width(), HEADER), Sense::hover());
    let painter = ui.painter_at(rect.expand2(vec2(12.0, 0.0)));
    let put = |x: Rangef, align, label: &str| {
        draw::text(&painter, Rect::from_x_y_ranges(x, rect.y_range()), align, label, regular(SMALL), palette.muted);
    };
    put(columns.hop, Align2::LEFT_CENTER, "Hop");
    put(columns.addr, Align2::LEFT_CENTER, tr!("Địa chỉ", "Address"));
    put(columns.name, Align2::LEFT_CENTER, tr!("Tên máy", "Host name"));
    put(columns.loss, Align2::RIGHT_CENTER, tr!("Mất gói", "Packet loss"));
    put(columns.last, Align2::RIGHT_CENTER, tr!("Hiện tại", "Latest"));
    put(columns.avg, Align2::RIGHT_CENTER, tr!("Trung bình", "Average"));
    for (value, label) in scale.labels(columns.lane.span(), 52.0) {
        // Số cuối có thêm đơn vị nên dài, phải lùi vào trong.
        let (align, nudge) = if value < scale.top { (Align2::CENTER_CENTER, 0.0) } else { (Align2::RIGHT_CENTER, 12.0) };
        let spot = pos2(lane_x(columns, scale, value) + nudge, rect.center().y);
        painter.text(spot, align, label, regular(SMALL), palette.muted);
    }
    painter.hline(rect.x_range(), rect.bottom(), Stroke::new(1.0, palette.line));
}

fn background(ui: &Ui, response: &Response, has_graph: bool, palette: &Palette) {
    if has_graph || response.hovered() {
        ui.painter().rect_filled(response.rect, 4.0, if has_graph { palette.selected } else { palette.hover });
    }
    if response.has_focus() {
        ui.painter().rect_stroke(response.rect, 4.0, Stroke::new(1.5, palette.latency), StrokeKind::Inside);
    }
}

/// Hai đường chạy dọc bảng: đường đi qua các hop ở cột đầu, và đường nối độ trễ trung bình ở cột cuối.
fn connect(painter: &Painter, columns: &Columns, scale: Scale, table: &[HopRow], rows: &[Response], palette: &Palette) {
    let Some((first, last)) = rows.first().zip(rows.last()) else { return };
    for (value, _) in scale.ticks() {
        let x = columns.lane.min + value / scale.top * columns.lane.span();
        painter.vline(x, first.rect.top()..=last.rect.bottom(), Stroke::new(1.0, palette.line));
    }
    painter.vline(node(first.rect, columns).x, first.rect.top()..=last.rect.center().y, Stroke::new(2.0, palette.muted));
    let average = |(row, response): (&HopRow, &Response)| {
        let average = row.stats.avg_us? as f32 / 1000.0;
        Some(pos2(lane_x(columns, scale, average), response.rect.center().y))
    };
    let points = table.iter().zip(rows).filter_map(average).collect();
    painter.with_clip_rect(painter.clip_rect()).add(Shape::line(points, Stroke::new(2.0, palette.latency)));
}

fn node(row: Rect, columns: &Columns) -> Pos2 {
    pos2(columns.hop.min + 11.0, row.center().y)
}

fn lane_x(columns: &Columns, scale: Scale, ms: f32) -> f32 {
    columns.lane.min + (ms / scale.top).min(1.0) * columns.lane.span()
}

#[expect(clippy::too_many_arguments)]
fn paint(
    painter: &Painter,
    rect: Rect,
    columns: &Columns,
    scale: Scale,
    index: usize,
    row: &HopRow,
    names: &Names,
    has_graph: bool,
    palette: &Palette,
) {
    let background = if has_graph { palette.selected } else { palette.surface };
    let cell = |x: Rangef| Rect::from_x_y_ranges(x, rect.y_range());
    let put = |x: Rangef, align, text: String, color| draw::text(painter, cell(x), align, text, regular(BODY), color);
    let node = node(rect, columns);
    let silent = row.hop.addr.is_none();

    painter.circle(node, 4.5, if silent { background } else { palette.muted }, Stroke::new(1.5, palette.muted));
    if row.subject == Subject::Destination {
        painter.circle(node, 7.0, background, Stroke::new(2.0, palette.ink));
        painter.circle_filled(node, 3.0, palette.ink);
    }
    put(Rangef::new(node.x, columns.hop.min + 38.0), Align2::RIGHT_CENTER, (index + 1).to_string(), palette.ink);

    match row.hop.addr {
        Some(addr) => {
            let spot = {
                let plus = if row.hop.others.is_empty() { 4.0 } else { 26.0 };
                let room = Rangef::new(columns.addr.min, columns.addr.max - plus);
                draw::address(painter, cell(room), Align2::LEFT_CENTER, &addr.to_string(), regular(BODY), palette.ink)
            };
            if !row.hop.others.is_empty() {
                let rest = Rangef::new(spot.right() + 6.0, columns.name.min);
                draw::text(painter, cell(rest), Align2::LEFT_CENTER, format!("+{}", row.hop.others.len()), regular(SMALL), palette.muted);
            }
        }
        None => {
            _ = put(
                Rangef::new(columns.addr.min, columns.name.max),
                Align2::LEFT_CENTER,
                tr!("không trả lời", "no reply").into(),
                palette.muted,
            )
        }
    }
    if let Some(name) = name(names, row.hop.addr) {
        put(columns.name, Align2::LEFT_CENTER, name.to_owned(), palette.muted);
    }
    if row.stats.sent == 0 {
        return;
    }
    let loss = row.stats.loss();
    if !silent {
        let color = if loss > 0.0 { palette.ink } else { palette.muted };
        put(columns.loss, Align2::RIGHT_CENTER, format::percent(loss), color);
        loss_bar(painter, cell(Rangef::new(columns.loss.min + 12.0, columns.loss.max - 46.0)), loss, row.carried, palette);
    }
    put(columns.last, Align2::RIGHT_CENTER, format::ms_or_dash(row.stats.last_us), palette.ink);
    put(columns.avg, Align2::RIGHT_CENTER, format::ms_or_dash(row.stats.avg_us), palette.ink);

    let (Some(least), Some(most), Some(average)) = (row.stats.min_us, row.stats.max_us, row.stats.avg_us) else { return };
    let x = |us: u32| lane_x(columns, scale, us as f32 / 1000.0);
    let band = Rect::from_x_y_ranges(x(least)..=x(most).max(x(least) + 2.0), rect.center().y - 4.0..=rect.center().y + 4.0);
    painter.rect_filled(band, 3.0, palette.latency.gamma_multiply(0.28));
    if most as f32 / 1000.0 > scale.top {
        // Mũi tên nhỏ: có lần trễ hơn cả thang đo.
        let tip = pos2(columns.lane.max + 8.0, rect.center().y);
        painter.add(Shape::line(vec![tip + vec2(-4.0, -4.0), tip, tip + vec2(-4.0, 4.0)], Stroke::new(1.5, palette.latency)));
    }
    painter.circle(pos2(x(average), rect.center().y), 4.0, palette.latency, Stroke::new(2.0, background));
}

/// Đỏ là phần mất gói kéo dài tới tận đích; xám là phần chỉ do router này lười trả lời.
fn loss_bar(painter: &Painter, cell: Rect, loss: f32, carried: f32, palette: &Palette) {
    if loss <= 0.0 {
        return;
    }
    let whole = Rect::from_center_size(cell.center(), vec2(cell.width(), 6.0));
    let bar = |share: f32| whole.with_max_x(whole.left() + (share * whole.width()).max(2.0));
    painter.rect_filled(whole, 1.0, palette.muted.gamma_multiply(0.18));
    painter.rect_filled(bar(loss), 1.0, palette.muted.gamma_multiply(0.6));
    if carried > 0.0 {
        painter.rect_filled(bar(carried), 1.0, palette.loss);
    }
}

fn describe(index: usize, row: &HopRow, names: &Names) -> String {
    let number = index + 1;
    let Some(addr) = row.hop.addr else { return trf!("Hop {number}, không trả lời", "Hop {number}, no reply") };
    let name = name(names, Some(addr)).map_or(String::new(), |name| format!(", {name}"));
    let (loss, average) = (format::percent(row.stats.loss()), format::ms_or_dash(row.stats.avg_us));
    trf!(
        "Hop {number}, {addr}{name}, mất gói {loss}, trung bình {average} ms",
        "Hop {number}, {addr}{name}, packet loss {loss}, average {average} ms"
    )
}

fn menu(response: &Response, row: &HopRow, names: &Names) {
    let Some(addr) = row.hop.addr else { return };
    response.context_menu(|ui| {
        if ui.button(tr!("Chép địa chỉ", "Copy address")).clicked() {
            ui.copy_text(addr.to_string());
            ui.close();
        }
        if let Some(name) = name(names, Some(addr))
            && ui.button(tr!("Chép tên máy", "Copy host name")).clicked()
        {
            ui.copy_text(name.to_owned());
            ui.close();
        }
    });
}

fn details(ui: &mut Ui, index: usize, row: &HopRow, names: &Names, has_graph: bool) {
    let stats = &row.stats;
    let title = match row.hop.addr {
        Some(addr) => format!("Hop {}: {}", index + 1, name(names, Some(addr)).map_or(addr.to_string(), |name| format!("{name} ({addr})"))),
        None => trf!("Hop {}: router ở đây không trả lời", "Hop {}: the router here does not reply", index + 1),
    };
    ui.label(RichText::new(title).strong());
    if !row.hop.others.is_empty() {
        let others: Vec<_> = row.hop.others.iter().map(IpAddr::to_string).collect();
        ui.label(trf!(
            "Nhà mạng chia tải ở hop này, thỉnh thoảng {} trả lời thay.",
            "The provider shares the load at this hop, sometimes {} replies instead.",
            others.join(", ")
        ));
    }
    if let (Some(least), Some(most)) = (stats.min_us, stats.max_us) {
        ui.label(trf!(
            "Độ trễ thấp nhất {} ms, cao nhất {} ms",
            "Lowest latency {} ms, highest {} ms",
            format::ms(least),
            format::ms(most)
        ));
        if let Some(jitter) = stats.jitter_us {
            ui.label(trf!(
                "Chênh nhau trung bình {} ms giữa hai lần đo",
                "Differs by {} ms on average from one probe to the next",
                format::ms(jitter)
            ));
        }
    }
    if stats.lost > 0 && row.hop.addr.is_some() {
        ui.label(trf!("Mất {} trong {} gói", "Lost {} of {} packets", stats.lost, stats.sent));
        if row.carried <= 0.0 {
            ui.label(tr!(
                "Các hop sau không mất gói, nên router này chỉ bớt trả lời chứ đường truyền vẫn tốt.",
                "The hops after it lose nothing, so this router just replies less often and the connection is fine."
            ));
        } else if row.carried < stats.loss() {
            ui.label(trf!(
                "Phần mất thật, kéo dài tới đích, là {}.",
                "The real loss, carried on to the target, is {}.",
                format::percent(row.carried)
            ));
        }
    }
    ui.label(
        RichText::new(if has_graph {
            tr!("Bấm để bỏ đồ thị của hop này", "Click to remove the graph of this hop")
        } else {
            tr!("Bấm để thêm đồ thị của hop này", "Click to add the graph of this hop")
        })
        .weak(),
    );
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::route::testing::route;

    fn stats(lost: u32, avg_ms: u32, max_ms: u32) -> HopStats {
        let answered = |ms: u32| (lost < 100).then_some(ms * 1000);
        HopStats { sent: 100, lost, avg_us: answered(avg_ms), min_us: answered(1), max_us: answered(max_ms), ..HopStats::default() }
    }

    #[test]
    fn rows_follow_the_route_not_the_statistics() {
        let path = route("1 2 D");
        let extra = [stats(0, 1, 1), stats(0, 2, 2), stats(5, 3, 3), stats(100, 0, 0)];
        let table = rows(&path, &extra);
        assert_eq!(table.iter().map(|r| r.stats.lost).collect::<Vec<_>>(), [0, 0, 5]);
        assert_eq!(table.iter().map(|r| r.subject).collect::<Vec<_>>(), [Subject::Hop(0), Subject::Hop(1), Subject::Destination]);
        assert_eq!(table[1].carried, 0.0, "không tính phần mất gói của hop thừa");
        assert_eq!(rows(&path, &extra[..1])[2].stats, HopStats::default());
        assert!(!rows(&route("1 2"), &[]).iter().any(|row| row.subject == Subject::Destination));
    }

    #[test]
    fn graphs_follow_the_choices() {
        use Subject::{Destination, Hop};
        let (path, silent) = (route("1 2 D"), route("1 2"));
        let mut graphs = Graphs::only(Destination);
        graphs.toggle(Hop(1), &path);
        assert_eq!(graphs.shown(&path), [Hop(1), Destination]);
        assert_eq!(graphs.shown(&silent), [Hop(1), Destination], "đích không trả lời vẫn được vẽ khi đã chọn");
        assert_eq!(graphs.shown(&route("1 D")), [Destination], "hop không còn trong đường thì thôi");
        graphs.replace(Hop(1), Hop(0), &path);
        assert_eq!(graphs.shown(&path), [Hop(0), Destination]);
        graphs.toggle(Destination, &path);
        assert_eq!(graphs.shown(&path), [Hop(0)]);

        let mut all = Graphs::All;
        assert_eq!(all.shown(&path), [Hop(0), Hop(1), Destination]);
        assert_eq!(all.shown(&silent), [Hop(0), Hop(1)]);
        all.toggle(Hop(0), &path);
        assert_eq!(all, Graphs::Some([Hop(1), Destination].into()));
    }

    #[test]
    fn loss_is_split_into_real_and_lazy_router() {
        let path = route("1 2 D");
        let table = rows(&path, &[stats(0, 1, 1), stats(50, 2, 2), stats(10, 3, 3)]);
        assert_eq!(table.iter().map(|r| r.carried).collect::<Vec<_>>(), [0.0, 0.1, 0.1]);
    }

    #[test]
    fn one_spike_does_not_flatten_the_chart() {
        let path = route("1 2 D");
        assert_eq!(lane_top(&rows(&path, &[stats(0, 1, 900), stats(0, 5, 6), stats(0, 10, 12)])), 15.0);
        assert_eq!(lane_top(&rows(&path, &[stats(0, 1, 2), stats(0, 5, 6), stats(0, 10, 12)])), 12.0);
        assert_eq!(lane_top(&rows(&path, &[stats(100, 0, 0)])), 0.0);
    }
}
