//! Danh sách các lần đổi đường và bảng so sánh hai đường.

use super::draw;
use super::hops::{self, Names};
use super::theme::{BODY, Palette, SMALL, bold, palette, regular};
use crate::format::{self, capitalized};
use crate::history::{Comparison, Pick, Side};
use crate::model::Millis;
use crate::monitor::Target;
use crate::route::diff::{Row, RowKind, align, difference};
use crate::stats::HopStats;
use crate::store::RouteRow;
use egui::epaint::CubicBezierShape;
use egui::{
    Align2, CentralPanel, Color32, Frame, Margin, Painter, Panel, Pos2, Rangef, Rect, RichText, Role, ScrollArea, Sense, Stroke, Ui,
    WidgetInfo, pos2, vec2,
};
use std::net::IpAddr;

/// Độ trễ và mất gói tới đích thay đổi thế nào. `None` nếu một bên không có số đo tới đích.
pub fn effect(comparison: &Comparison) -> Option<String> {
    let (before, after) = (arrival(&comparison.a)?, arrival(&comparison.b)?);
    let latency = match (before.0, after.0) {
        (None, None) => return Some("Đích không trả lời ở cả hai đường.".into()),
        (Some(_), None) => return Some("Đích không còn trả lời.".into()),
        (None, Some(now)) => format!("Đích trả lời lại, độ trễ {} ms.", format::ms(now)),
        (Some(old), Some(new)) => {
            let (from, to, gap) = (format::ms(old), format::ms(new), format::ms(old.abs_diff(new)));
            // Chênh lệch nhỏ cỡ này thì hai lần đo trên cùng một đường cũng có.
            if old.abs_diff(new) < (old / 33).max(500) {
                format!("Độ trễ tới đích gần như không đổi ({to} ms).")
            } else if new > old {
                format!("Tới đích chậm hơn {gap} ms (từ {from} lên {to} ms).")
            } else {
                format!("Tới đích nhanh hơn {gap} ms (từ {from} xuống {to} ms).")
            }
        }
    };
    let (from, to) = (format::percent(before.1), format::percent(after.1));
    let loss = if from == to {
        if after.1 == 0.0 { "Không mất gói.".into() } else { format!("Mất gói vẫn là {to}.") }
    } else if after.1 > before.1 {
        format!("Mất gói tăng từ {from} lên {to}.")
    } else {
        format!("Mất gói giảm từ {from} xuống {to}.")
    };
    Some(format!("{latency} {loss}"))
}

/// Độ trễ trung bình tới đích và tỉ lệ mất gói. `None` nếu không có số đo.
fn arrival(side: &Side) -> Option<(Option<u32>, f32)> {
    let end = side.stats.get(side.route.hops.len().checked_sub(1)?).filter(|stats| stats.sent > 0)?;
    Some(if side.route.reached { (end.avg_us, end.loss()) } else { (None, 1.0) })
}

/// Điều người dùng vừa chọn để so sánh.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Choice {
    Change(i64),
    TwoTimes,
}

/// Danh sách các lần đổi đường, mới nhất ở trên.
pub fn list(ui: &mut Ui, target: &Target, pick: Option<Pick>, now: Millis) -> Option<Choice> {
    let mut choice = None;
    let two_times = matches!(pick, Some(Pick::Times(..)));
    if ui.add_sized([ui.available_width(), 28.0], egui::Button::new("So sánh hai thời điểm").selected(two_times)).clicked() {
        choice = Some(Choice::TwoTimes);
    }
    let pairs: Vec<&[RouteRow]> = target.routes.windows(2).filter(|pair| !pair[1].baseline).rev().collect();
    ui.add_space(4.0);
    let changes = ScrollArea::vertical().id_salt("các lần đổi đường").min_scrolled_height(42.0).auto_shrink(false);
    changes.show_rows(ui, 42.0, pairs.len(), |ui, visible| {
        for pair in &pairs[visible] {
            let [old, new] = pair else { continue };
            if change(ui, old, new, pick == Some(Pick::Change(new.id)), now) {
                choice = Some(Choice::Change(new.id));
            }
        }
    });
    choice
}

fn change(ui: &mut Ui, old: &RouteRow, new: &RouteRow, is_picked: bool, now: Millis) -> bool {
    let palette = palette(ui);
    let (rect, response) = ui.allocate_exact_size(vec2(ui.available_width(), 42.0), Sense::click());
    let at = format::moment(new.first, now);
    let what = difference(&old.route, &new.route, &align(&old.route, &new.route));
    response.widget_info(|| WidgetInfo::selected(Role::ListItem, true, is_picked, format!("Đổi đường lúc {at}. {what}")));
    let painter = ui.painter_at(rect);
    draw::backdrop(&painter, &response, is_picked, palette);
    draw::diamond(&painter, pos2(rect.left() + 14.0, rect.top() + 14.0), 5.5, palette.detour, Stroke::NONE);
    let line = |top: f32| Rect::from_min_max(pos2(rect.left() + 28.0, rect.top() + top), pos2(rect.right() - 6.0, rect.top() + top + 18.0));
    draw::text(&painter, line(5.0), Align2::LEFT_CENTER, at, bold(BODY), palette.ink);
    draw::text(&painter, line(22.0), Align2::LEFT_CENTER, what.as_str(), regular(SMALL), palette.muted);
    response.on_hover_text(what).clicked()
}

const ROW: f32 = 24.0;
/// Hàng của hop bị thay, có tên máy nằm dưới địa chỉ.
const TALL_ROW: f32 = 40.0;
const HEADER: f32 = 38.0;
/// Hai đường ray tách ra xa trục giữa chừng này.
const APART: f32 = 17.0;

/// Tên gọi hai bên, dạng ngắn và dạng dài.
fn sides(pick: Pick) -> [(&'static str, &'static str); 2] {
    match pick {
        Pick::Change(_) => [("trước", "đường trước"), ("sau", "đường sau")],
        Pick::Times(..) => [("A", "mốc A"), ("B", "mốc B")],
    }
}

/// Vị trí ngang của các cột.
struct Columns {
    old_addr: Rangef,
    old_hop: Rangef,
    rails: Rangef,
    new_hop: Rangef,
    new_addr: Rangef,
    loss: [Rangef; 2],
    average: [Rangef; 2],
}

impl Columns {
    const HOP: f32 = 28.0;
    const RAILS: f32 = 70.0;
    const LOSS: f32 = 52.0;
    const AVERAGE: f32 = 60.0;
    const FIXED: f32 = 2.0 * (Self::HOP + Self::LOSS + Self::AVERAGE) + Self::RAILS;
    /// Vừa đủ cho địa chỉ IPv4 dài nhất.
    const LEAST_ADDR: f32 = 112.0;
    /// Địa chỉ IPv6 dài hơn nữa thì rút gọn.
    const LEAST_ADDR_V6: f32 = 180.0;
    /// Chừa cho thanh cuộn dọc.
    const MARGIN: f32 = 12.0;

    /// Hẹp hơn mức này thì phải cuộn ngang. `addr` là chỗ cần cho địa chỉ dài nhất.
    fn least(addr: f32) -> f32 {
        Self::FIXED + 2.0 * addr + Self::MARGIN
    }

    fn fit(whole: Rangef, addr: f32) -> Self {
        let addr = ((whole.span() - Self::FIXED - Self::MARGIN) / 2.0).clamp(addr, addr.max(260.0));
        let mut left = whole.min;
        let mut next = |width: f32| {
            left += width;
            Rangef::new(left - width, left)
        };
        Self {
            old_addr: next(addr),
            old_hop: next(Self::HOP),
            rails: next(Self::RAILS),
            new_hop: next(Self::HOP),
            new_addr: next(addr),
            loss: [next(Self::LOSS), next(Self::LOSS)],
            average: [next(Self::AVERAGE), next(Self::AVERAGE)],
        }
    }
}

/// Hai đường cạnh nhau. Chỗ giống nhau thì chung một đường ray, chỗ khác nhau thì tách làm đôi.
pub fn table(ui: &mut Ui, comparison: &Comparison, names: &Names, pick: Pick, now: Millis) {
    let palette = palette(ui);
    let Comparison { a, b, rows } = comparison;
    ui.horizontal_wrapped(|ui| {
        ui.spacing_mut().item_spacing.x = 5.0;
        ui.label(RichText::new(format!("{}.", difference(&a.route, &b.route, rows))).font(bold(BODY)));
        ui.label(effect(comparison).unwrap_or_else(|| "Chưa đủ số đo ở cả hai phía để so sánh độ trễ.".into()));
    });
    ScrollArea::horizontal().id_salt("cả bảng so sánh").auto_shrink(false).show(ui, |ui| {
        let addresses = [a, b].into_iter().flat_map(|side| side.route.hops.iter().filter_map(|hop| hop.addr));
        let addr = (hops::widest(ui, addresses) + 10.0).clamp(Columns::LEAST_ADDR, Columns::LEAST_ADDR_V6);
        ui.set_min_width(Columns::least(addr));
        let columns = Columns::fit(ui.available_rect_before_wrap().x_range(), addr);
        header(ui, &columns, comparison, pick, now, palette);
        ScrollArea::vertical().id_salt("bảng so sánh").min_scrolled_height(ROW).auto_shrink(false).show(ui, |ui| {
            let heights: Vec<f32> = rows.iter().map(|row| height(row, comparison, names)).collect();
            let (whole, _) = ui.allocate_exact_size(vec2(ui.available_width(), heights.iter().sum::<f32>() + 6.0), Sense::hover());
            let mut top = whole.top();
            let place = |height: &f32| {
                top += height;
                Rect::from_x_y_ranges(whole.x_range(), top - height..=top)
            };
            let places: Vec<Rect> = heights.iter().map(place).collect();
            rails(&ui.painter_at(whole), &columns, whole.top(), rows, &places, palette);
            for (index, (row, place)) in rows.iter().zip(places).enumerate() {
                let response = ui.interact(place, ui.scope_id().with(("hàng so sánh", index)), Sense::hover());
                response.widget_info(|| WidgetInfo::labeled(Role::Row, true, describe(row, comparison, names, pick)));
                paint(&ui.painter_at(place), place, &columns, row, comparison, names, palette);
                response.on_hover_ui_at_pointer(|ui| details(ui, row, comparison, names, pick));
            }
        });
    });
}

fn height(row: &Row, Comparison { a, b, .. }: &Comparison, names: &Names) -> f32 {
    let named = |side: &Side, hop: Option<usize>| hop.is_some_and(|hop| hops::name(names, side.route.addr(hop)).is_some());
    if is_split(row) && (named(a, row.old) || named(b, row.new)) { TALL_ROW } else { ROW }
}

fn measured(side: &Side) -> String {
    if side.stats.is_empty() { "không có số đo".into() } else { format!("tính trong {}", format::duration(side.to - side.from)) }
}

fn header(ui: &mut Ui, columns: &Columns, comparison: &Comparison, pick: Pick, now: Millis, palette: &Palette) {
    let (rect, _) = ui.allocate_exact_size(vec2(ui.available_width(), HEADER), Sense::hover());
    let painter = ui.painter_at(rect);
    let upper = |x: Rangef| Rect::from_x_y_ranges(x, rect.top()..=rect.top() + 19.0);
    let lower = |x: Rangef| Rect::from_x_y_ranges(x, rect.top() + 18.0..=rect.bottom() - 2.0);
    let (old, new) = match pick {
        Pick::Change(_) => {
            (format!("Trước {}", format::moment(comparison.b.from, now)), format!("Từ {}", format::moment(comparison.b.from, now)))
        }
        Pick::Times(a, b) => (format!("Mốc A, {}", format::moment(a, now)), format!("Mốc B, {}", format::moment(b, now))),
    };
    let left = Rangef::new(columns.old_addr.min, columns.old_hop.max);
    let right = Rangef::new(columns.new_hop.min, columns.new_addr.max);
    draw::text(&painter, upper(left), Align2::RIGHT_CENTER, old, bold(BODY), palette.ink);
    draw::text(&painter, lower(left), Align2::RIGHT_CENTER, measured(&comparison.a), regular(SMALL), palette.muted);
    draw::text(&painter, upper(right), Align2::LEFT_CENTER, new, bold(BODY), palette.ink);
    draw::text(&painter, lower(right), Align2::LEFT_CENTER, measured(&comparison.b), regular(SMALL), palette.muted);
    for (title, both) in [("Mất gói", columns.loss), ("Trung bình (ms)", columns.average)] {
        draw::text(&painter, upper(Rangef::new(both[0].min, both[1].max)), Align2::RIGHT_CENTER, title, regular(SMALL), palette.ink);
        for (column, (side, _)) in both.into_iter().zip(sides(pick)) {
            draw::text(&painter, lower(column), Align2::RIGHT_CENTER, side, regular(SMALL), palette.muted);
        }
    }
}

fn is_split(row: &Row) -> bool {
    matches!(row.kind, RowKind::Changed | RowKind::Added | RowKind::Removed)
}

/// Dòng đầu của một hàng, chỗ có địa chỉ và các con số.
fn first_line(place: &Rect) -> Rect {
    place.with_max_y(place.top() + ROW)
}

fn rails(painter: &Painter, columns: &Columns, top: f32, rows: &[Row], places: &[Rect], palette: &Palette) {
    let center = columns.rails.center();
    let last_old = rows.iter().rposition(|row| row.old.is_some());
    let last_new = rows.iter().rposition(|row| row.new.is_some());
    let mut from = (pos2(center, top), false);
    for (index, (row, place)) in rows.iter().zip(places).enumerate() {
        let to = (pos2(center, first_line(place).center().y), is_split(row));
        if from.1 || to.1 {
            let old = palette.muted.gamma_multiply(0.7);
            for (side, last, color) in [(-APART, last_old, old), (APART, last_new, palette.detour)] {
                if Some(index) <= last {
                    let end = |(spot, split): (Pos2, bool)| spot + vec2(if split { side } else { 0.0 }, 0.0);
                    curve(painter, end(from), end(to), Stroke::new(3.0, color));
                }
            }
        } else {
            painter.line_segment([from.0, to.0], Stroke::new(3.0, palette.muted));
        }
        from = to;
    }
}

fn curve(painter: &Painter, from: Pos2, to: Pos2, stroke: Stroke) {
    let middle = f32::midpoint(from.y, to.y);
    let points = [from, pos2(from.x, middle), pos2(to.x, middle), to];
    painter.add(CubicBezierShape::from_points_stroke(points, false, Color32::TRANSPARENT, stroke));
}

fn stats_of(side: &Side, hop: Option<usize>) -> Option<&HopStats> {
    side.stats.get(hop?).filter(|stats| stats.sent > 0)
}

fn paint(painter: &Painter, rect: Rect, columns: &Columns, row: &Row, comparison: &Comparison, names: &Names, palette: &Palette) {
    let Comparison { a, b, .. } = comparison;
    let line = first_line(&rect);
    let cell = |x: Rangef| Rect::from_x_y_ranges(x, line.y_range());
    let below = |x: Rangef| Rect::from_x_y_ranges(x, line.bottom() - 4.0..=rect.bottom() - 2.0);
    let split = is_split(row);
    let center = pos2(columns.rails.center(), line.center().y);
    let is_end = |side: &Side, hop: Option<usize>| side.route.reached && hop.is_some_and(|hop| hop + 1 == side.route.hops.len());

    if split {
        if row.old.is_some() {
            painter.circle(center - vec2(APART, 0.0), 5.0, palette.side, Stroke::new(2.0, palette.muted));
        }
        if row.new.is_some() {
            draw::diamond(painter, center + vec2(APART, 0.0), 7.0, palette.detour, Stroke::new(1.5, palette.side));
        }
    } else if is_end(a, row.old) && is_end(b, row.new) {
        painter.circle(center, 7.0, palette.side, Stroke::new(2.0, palette.ink));
        painter.circle_filled(center, 3.0, palette.ink);
    } else {
        let fill = if row.kind == RowKind::Same { palette.muted } else { palette.side };
        painter.circle(center, 5.0, fill, Stroke::new(2.0, palette.muted));
    }

    let strong = if split { palette.ink } else { palette.muted };
    let old_addr = Rangef::new(columns.old_addr.min, columns.old_addr.max - 4.0);
    let new_addr = Rangef::new(columns.new_addr.min, columns.new_addr.max - 8.0);
    for (side, hop, number, addr, align) in
        [(a, row.old, columns.old_hop, old_addr, Align2::RIGHT_CENTER), (b, row.new, columns.new_hop, new_addr, Align2::LEFT_CENTER)]
    {
        let Some(hop) = hop else { continue };
        let address = side.route.addr(hop).map_or("không trả lời".to_owned(), |addr| addr.to_string());
        draw::text(painter, cell(number), align, (hop + 1).to_string(), regular(BODY), strong);
        draw::address(painter, cell(addr), align, &address, regular(BODY), strong);
        if let Some(name) = hops::name(names, side.route.addr(hop)).filter(|_| split) {
            draw::text(painter, below(addr), align, name, regular(SMALL), palette.muted);
        }
    }

    let (before, after) = (stats_of(a, row.old), stats_of(b, row.new));
    // Chữ đậm là chỗ tệ đi rõ rệt.
    let slower = before
        .zip(after)
        .and_then(|(before, after)| Some((before.avg_us?, after.avg_us?)))
        .is_some_and(|(old, new)| new > old + (old / 5).max(1000));
    let lossier = before.zip(after).is_some_and(|(before, after)| heard(a, row.old) && after.loss() >= before.loss() + 0.01);
    let font = |worse: bool| if worse { bold(BODY) } else { regular(BODY) };
    let put = |x: Rangef, text: String, font, color| draw::text(painter, cell(x), Align2::RIGHT_CENTER, text, font, color);
    put(columns.loss[0], loss(a, row.old), regular(BODY), palette.muted);
    put(columns.loss[1], loss(b, row.new), font(lossier), palette.ink);
    put(columns.average[0], average(a, row.old), regular(BODY), palette.muted);
    put(columns.average[1], average(b, row.new), font(slower), palette.ink);
}

fn heard(side: &Side, hop: Option<usize>) -> bool {
    hop.is_some_and(|hop| side.route.addr(hop).is_some())
}

/// Hop im lặng thì không nói là mất 100% gói, vì nó vốn không trả lời.
fn loss(side: &Side, hop: Option<usize>) -> String {
    stats_of(side, hop).filter(|_| heard(side, hop)).map_or("–".into(), |stats| format::percent(stats.loss()))
}

fn average(side: &Side, hop: Option<usize>) -> String {
    format::ms_or_dash(stats_of(side, hop).and_then(|stats| stats.avg_us))
}

fn describe(row: &Row, Comparison { a, b, .. }: &Comparison, names: &Names, pick: Pick) -> String {
    let side = |side: &Side, hop: Option<usize>| match hop {
        Some(hop) => match side.route.addr(hop) {
            Some(addr) => {
                format!("hop {}, {addr}{}", hop + 1, hops::name(names, Some(addr)).map_or(String::new(), |name| format!(", {name}")))
            }
            None => format!("hop {}, không trả lời", hop + 1),
        },
        None => "không có".into(),
    };
    let kind = match row.kind {
        RowKind::Same => "Giống",
        RowKind::Changed => "Khác",
        RowKind::Added => "Thêm",
        RowKind::Removed => "Bớt",
        RowKind::Unknown => "Không rõ",
    };
    let [(_, before), (_, after)] = sides(pick);
    format!("{}: {}. {}: {}. {kind}", capitalized(before), side(a, row.old), capitalized(after), side(b, row.new))
}

fn details(ui: &mut Ui, row: &Row, Comparison { a, b, .. }: &Comparison, names: &Names, pick: Pick) {
    let [(_, before), (_, after)] = sides(pick);
    ui.label(RichText::new(match row.kind {
        RowKind::Same => "Router này có ở cả hai đường.".into(),
        RowKind::Changed => "Router ở chỗ này đã bị thay bằng router khác.".into(),
        RowKind::Added => format!("Router này chỉ có ở {after}."),
        RowKind::Removed => format!("Router này chỉ có ở {before}."),
        RowKind::Unknown => "Có bên không trả lời, nên không biết router có đổi hay không.".into(),
    }));
    for (title, side, hop) in [(before, a, row.old), (after, b, row.new)] {
        let Some(number) = hop else { continue };
        let Some(addr) = side.route.addr(number) else { continue };
        let name = hops::name(names, Some(addr)).map_or(addr.to_string(), |name| format!("{name} ({addr})"));
        ui.label(RichText::new(format!("{}: hop {}, {name}", capitalized(title), number + 1)).strong());
        ui.label(format!("Mất gói {}, độ trễ trung bình {} ms", loss(side, hop), average(side, hop)));
        let others: Vec<_> = side.route.hops[number].others.iter().map(IpAddr::to_string).collect();
        if !others.is_empty() {
            ui.label(format!("Chia tải với {}", others.join(", ")));
        }
    }
}

/// Khung chung của khu so sánh: danh sách bên trái, nội dung bên phải.
pub fn frame<R>(ui: &mut Ui, list: impl FnOnce(&mut Ui) -> R, content: impl FnOnce(&mut Ui)) -> R {
    let left = Panel::left("danh sách đổi đường").frame(Frame::new().inner_margin(Margin { right: 10, ..Margin::ZERO }));
    let chosen = left.default_size(228.0).size_range(180.0..=360.0).show(ui, list).inner;
    CentralPanel::default().frame(Frame::new().inner_margin(Margin { left: 14, ..Margin::ZERO })).show(ui, content);
    chosen
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::history::Side;
    use crate::route::testing::route;
    use crate::stats::HopStats;

    fn comparison(old: Option<(u32, u32)>, new: Option<(u32, u32)>) -> Comparison {
        let side = |end: Option<(u32, u32)>| {
            let end = end.map(|(ms, lost)| HopStats { sent: 100, lost, avg_us: (lost < 100).then_some(ms * 100), ..HopStats::default() });
            Side { from: 0, to: 1, route: route("1 D"), stats: [Some(HopStats::default()), end].into_iter().flatten().collect() }
        };
        let (a, b) = (side(old), side(new));
        let rows = align(&a.route, &b.route);
        Comparison { a, b, rows }
    }

    #[test]
    fn effect_compares_what_reaches_the_destination() {
        let text = |old, new| effect(&comparison(Some(old), Some(new))).unwrap();
        assert_eq!(text((61, 0), (185, 3)), "Tới đích chậm hơn 12,4 ms (từ 6,1 lên 18,5 ms). Mất gói tăng từ 0% lên 3%.");
        assert_eq!(text((185, 3), (61, 0)), "Tới đích nhanh hơn 12,4 ms (từ 18,5 xuống 6,1 ms). Mất gói giảm từ 3% xuống 0%.");
        assert_eq!(text((200, 0), (203, 0)), "Độ trễ tới đích gần như không đổi (20,3 ms). Không mất gói.");
        assert_eq!(text((200, 2), (203, 2)), "Độ trễ tới đích gần như không đổi (20,3 ms). Mất gói vẫn là 2%.");
        assert_eq!(text((200, 0), (0, 100)), "Đích không còn trả lời.");
        assert_eq!(text((0, 100), (200, 0)), "Đích trả lời lại, độ trễ 20,0 ms. Mất gói giảm từ 100% xuống 0%.");
    }

    #[test]
    fn header_tells_how_long_was_measured() {
        let mut side = comparison(Some((61, 0)), None).a;
        side.to = 120_000;
        assert_eq!(measured(&side), "tính trong 2 phút");
        side.stats.clear();
        assert_eq!(measured(&side), "không có số đo");
    }

    #[test]
    fn missing_measurements_are_not_a_result() {
        assert_eq!(effect(&comparison(None, Some((200, 0)))), None);
        assert_eq!(effect(&comparison(Some((200, 0)), None)), None);
    }
}
