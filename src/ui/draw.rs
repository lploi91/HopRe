//! Những nét vẽ dùng ở nhiều nơi.

use super::theme::Palette;
use egui::text::{LayoutJob, TextWrapping};
use egui::{Align2, Color32, FontId, Painter, Pos2, Rect, Response, Shape, Stroke, StrokeKind, pos2};

/// Viết một dòng chữ vào `rect`, dài quá thì cắt bớt bằng dấu `…`. Trả về chỗ chữ đã chiếm.
pub fn text(painter: &Painter, rect: Rect, align: Align2, text: impl Into<String>, font: FontId, color: Color32) -> Rect {
    let mut job = LayoutJob::simple_singleline(text.into(), font, color);
    job.wrap = TextWrapping::truncate_at_width(rect.width().max(0.0));
    let galley = painter.layout_job(job);
    let spot = align.align_size_within_rect(galley.size(), rect);
    painter.galley(spot.min, galley, color);
    spot
}

/// Viết một địa chỉ. Dài quá thì bớt ở giữa, vì các router của một nhà mạng thường chỉ khác nhau ở cuối.
pub fn address(painter: &Painter, rect: Rect, align: Align2, address: &str, font: FontId, color: Color32) -> Rect {
    let fits = |shown: &str| painter.layout_no_wrap(shown.to_owned(), font.clone(), color).size().x <= rect.width();
    text(painter, rect, align, shorten(address, fits), font, color)
}

fn shorten(address: &str, fits: impl Fn(&str) -> bool) -> String {
    // Chữ thường như "không trả lời" thì để nguyên; địa chỉ chỉ gồm chữ không dấu nên cắt ở đâu cũng được.
    if fits(address) || !address.is_ascii() {
        return address.to_owned();
    }
    let kept = |count: usize| format!("{}…{}", &address[..count - count / 2], &address[address.len() - count / 2..]);
    (2..address.len()).rev().map(kept).find(|shown| fits(shown)).unwrap_or_else(|| address.to_owned())
}

/// Nền của một hàng bấm được: đang chọn, đang rê chuột tới, hay đang được chọn bằng bàn phím.
pub fn backdrop(painter: &Painter, response: &Response, is_selected: bool, palette: &Palette) {
    if is_selected || response.hovered() {
        painter.rect_filled(response.rect, 5.0, if is_selected { palette.selected } else { palette.hover });
    }
    if response.has_focus() {
        painter.rect_stroke(response.rect, 5.0, Stroke::new(1.5, palette.latency), StrokeKind::Inside);
    }
}

/// Hình thoi luôn có nghĩa là đổi đường.
pub fn diamond(painter: &Painter, center: Pos2, radius: f32, fill: Color32, stroke: Stroke) {
    let Pos2 { x, y } = center;
    let corners = vec![pos2(x, y - radius), pos2(x + radius, y), pos2(x, y + radius), pos2(x - radius, y)];
    painter.add(Shape::convex_polygon(corners, fill, stroke));
}

#[cfg(test)]
mod tests {
    use super::shorten;

    #[test]
    fn long_address_keeps_both_ends() {
        let short = |address: &str, room: usize| shorten(address, |shown| shown.chars().count() <= room);
        assert_eq!(short("2001:db8:4860:4860::8888", 24), "2001:db8:4860:4860::8888");
        assert_eq!(short("2001:db8:4860:4860::8888", 15), "2001:db…0::8888");
        assert_eq!(short("không trả lời", 3), "không trả lời", "không phải địa chỉ thì để nguyên");
    }
}
