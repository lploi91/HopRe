//! Vẽ giao diện bằng CPU, không cần card đồ hoạ hay trình điều khiển nào.
//!
//! egui giao cho nơi vẽ những tam giác có màu và có hoa văn. Ở đây mỗi tam giác được tô theo từng hàng điểm, và kết quả
//! giống hình do card đồ hoạ vẽ.

use egui::epaint::{ClippedPrimitive, ImageData, Primitive, Vertex};
use egui::{Color32, Rect, TextureFilter, TextureId, TexturesDelta};
use std::collections::HashMap;
use std::ops::Range;

/// Toạ độ được làm tròn tới chừng này phần của một điểm, như trên card đồ hoạ.
const PARTS: i64 = 256;
/// Hình nhỏ hơn chừng này điểm thì chia cho nhiều luồng chỉ thêm chậm.
const WORTH_SHARING: usize = 200_000;
const MOST_THREADS: usize = 4;

/// Hoa văn mà egui đã giao: các con chữ, và hình xem trước của báo cáo.
#[derive(Default)]
pub struct Textures(HashMap<TextureId, Texture>);

struct Texture {
    size: [usize; 2],
    pixels: Vec<Color32>,
    /// Lấy đúng điểm gần nhất, không hoà với các điểm bên cạnh.
    sharp: bool,
}

impl Textures {
    /// Nhận hoa văn mới. Gọi trước khi vẽ.
    pub fn update(&mut self, delta: &TexturesDelta) {
        for (id, change) in delta.set.iter().flat_map(|(id, changes)| changes.iter().map(move |change| (id, change))) {
            let ImageData::Color(image) = &change.image;
            let Some([left, top]) = change.pos else {
                let sharp = change.options.magnification == TextureFilter::Nearest;
                self.0.insert(*id, Texture { size: image.resolution(), pixels: image.pixels().to_vec(), sharp });
                continue;
            };
            let Some(texture) = self.0.get_mut(id) else { continue };
            for (row, line) in image.pixels().chunks_exact(image.resolution()[0].max(1)).enumerate() {
                let start = (top + row) * texture.size[0] + left;
                texture.pixels[start..start + line.len()].copy_from_slice(line);
            }
        }
    }

    /// Bỏ hoa văn không dùng nữa. Gọi sau khi vẽ.
    pub fn free(&mut self, delta: &TexturesDelta) {
        delta.free.iter().for_each(|id| _ = self.0.remove(id));
    }
}

/// Vẽ lên `pixels`, mỗi điểm là `0x00RRGGBB`, mỗi hàng `width` điểm. `scale` là số điểm ảnh của một đơn vị egui.
pub fn paint(textures: &Textures, shapes: &[ClippedPrimitive], scale: f32, background: Color32, width: usize, pixels: &mut [u32]) {
    if width == 0 || pixels.is_empty() {
        return;
    }
    let height = pixels.len() / width;
    let spare = std::thread::available_parallelism().map_or(1, usize::from).min(MOST_THREADS);
    let threads = if pixels.len() < WORTH_SHARING { 1 } else { spare };
    let share = height.div_ceil(threads);
    let work = |index: usize, pixels: &mut [u32]| {
        let first = index * share;
        let mut band = Band { rows: first..first + pixels.len() / width, width, pixels };
        band.pixels.fill(solid(background));
        shapes.iter().for_each(|shape| band.draw(textures, shape, scale));
    };
    std::thread::scope(|scope| {
        let mut bands = pixels.chunks_mut(share * width).enumerate();
        let own = bands.next();
        for (index, band) in bands {
            scope.spawn(move || work(index, band));
        }
        own.into_iter().for_each(|(index, band)| work(index, band));
    });
}

/// Những hàng điểm liền nhau do một luồng vẽ.
struct Band<'a> {
    rows: Range<usize>,
    width: usize,
    pixels: &'a mut [u32],
}

/// Phần được phép vẽ, tính bằng điểm ảnh.
struct Clip {
    columns: Range<i64>,
    rows: Range<i64>,
}

impl Band<'_> {
    fn draw(&mut self, textures: &Textures, shape: &ClippedPrimitive, scale: f32) {
        let clip = self.clip(shape.clip_rect, scale);
        if clip.columns.is_empty() || clip.rows.is_empty() {
            return;
        }
        match &shape.primitive {
            Primitive::Mesh(mesh) => {
                let Some(texture) = textures.0.get(&mesh.texture_id).filter(|texture| !texture.pixels.is_empty()) else { return };
                for corners in mesh.indices.as_chunks::<3>().0 {
                    self.triangle(texture, corners.map(|index| &mesh.vertices[index as usize]), scale, &clip);
                }
            }
            Primitive::Clear(area) => {
                let area = self.clip(area.intersect(shape.clip_rect), scale);
                for row in area.rows {
                    self.line(row, area.columns.clone()).fill(0);
                }
            }
            // Chỉ card đồ hoạ mới chạy được. Chương trình này không dùng.
            Primitive::Callback(_) => {}
        }
    }

    fn clip(&self, area: Rect, scale: f32) -> Clip {
        let edge = |at: f32, most: usize| ((at * scale).round() as i64).clamp(0, most as i64);
        let rows = edge(area.min.y, self.rows.end).max(self.rows.start as i64)..edge(area.max.y, self.rows.end);
        Clip { columns: edge(area.min.x, self.width)..edge(area.max.x, self.width), rows }
    }

    fn line(&mut self, row: i64, columns: Range<i64>) -> &mut [u32] {
        let start = (row as usize - self.rows.start) * self.width;
        &mut self.pixels[start + columns.start as usize..start + columns.end.max(columns.start) as usize]
    }

    fn triangle(&mut self, texture: &Texture, corners: [&Vertex; 3], scale: f32, clip: &Clip) {
        if corners.iter().all(|corner| corner.color == Color32::TRANSPARENT) {
            return;
        }
        let [a, mut b, mut c] = corners.map(|corner| Corner::new(corner, scale));
        let first = a.y.min(b.y).min(c.y).div_euclid(PARTS).max(clip.rows.start);
        let last = (a.y.max(b.y).max(c.y).div_euclid(PARTS) + 1).min(clip.rows.end);
        if first >= last {
            return;
        }
        let area = (b.x - a.x) * (c.y - a.y) - (b.y - a.y) * (c.x - a.x);
        if area == 0 {
            return;
        }
        if area < 0 {
            std::mem::swap(&mut b, &mut c);
        }
        let edges = [Edge::new(&a, &b), Edge::new(&b, &c), Edge::new(&c, &a)];
        let ink = Ink::new(texture, [&a, &b, &c]);
        for row in first..last {
            let mut columns = clip.columns.clone();
            edges.iter().for_each(|edge| edge.narrow(row, &mut columns));
            if !columns.is_empty() {
                ink.fill(row, columns.start, self.line(row, columns));
            }
        }
    }
}

struct Corner {
    /// Tính bằng một phần `PARTS` của điểm ảnh.
    x: i64,
    y: i64,
    color: Color32,
    uv: [f32; 2],
}

impl Corner {
    fn new(vertex: &Vertex, scale: f32) -> Self {
        // Hình nằm quá xa cửa sổ thì kéo lại gần, để phép nhân bên dưới không tràn số.
        let place = |at: f32| (at * scale * PARTS as f32).round().clamp(-3e7, 3e7) as i64;
        Self { x: place(vertex.pos.x), y: place(vertex.pos.y), color: vertex.color, uv: [vertex.uv.x, vertex.uv.y] }
    }
}

/// Một cạnh, phần bên trong tam giác nằm ở phía dương.
struct Edge {
    from: [i64; 2],
    along: [i64; 2],
    /// Điểm nằm đúng trên cạnh chung của hai tam giác chỉ thuộc về một tam giác, nếu không nó bị tô hai lần.
    least: i64,
}

impl Edge {
    fn new(from: &Corner, to: &Corner) -> Self {
        let along = [to.x - from.x, to.y - from.y];
        let is_top_or_left = along[1] < 0 || (along[1] == 0 && along[0] > 0);
        Self { from: [from.x, from.y], along, least: if is_top_or_left { 0 } else { 1 } }
    }

    /// Bỏ khỏi `columns` những cột mà tâm điểm nằm ngoài cạnh này.
    fn narrow(&self, row: i64, columns: &mut Range<i64>) {
        const HALF: i64 = PARTS / 2;
        let need = self.least - self.along[0] * (row * PARTS + HALF - self.from[1]);
        let steep = self.along[1].abs();
        let start = steep * (self.from[0] - HALF);
        match self.along[1].signum() {
            0 if need > 0 => columns.end = columns.start,
            0 => {}
            // Phần bên trong ở bên phải cạnh: cột × steep × PARTS ≥ start + need.
            -1 => columns.start = columns.start.max(-(-(start + need)).div_euclid(steep * PARTS)),
            _ => columns.end = columns.end.min((start - need).div_euclid(steep * PARTS) + 1),
        }
    }
}

/// Một giá trị đổi đều trên mặt tam giác.
#[derive(Clone, Copy)]
struct Slope {
    start: f32,
    across: f32,
    down: f32,
}

impl Slope {
    fn at(&self, column: i64, row: i64) -> f32 {
        self.start + self.across * (column as f32 + 0.5) + self.down * (row as f32 + 0.5)
    }
}

/// Cách tô một tam giác.
enum Ink<'a> {
    Flat(Color32),
    Shaded([Slope; 4], Color32),
    Printed { texture: &'a Texture, color: Color32, place: [Slope; 2] },
    Mixed { texture: &'a Texture, color: [Slope; 4], place: [Slope; 2] },
}

impl<'a> Ink<'a> {
    fn new(texture: &'a Texture, corners: [&Corner; 3]) -> Self {
        let [a, b, c] = corners;
        let at = |corner: &Corner| [corner.x as f32 / PARTS as f32, corner.y as f32 / PARTS as f32];
        let ([ax, ay], [bx, by], [cx, cy]) = (at(a), at(b), at(c));
        let area = (bx - ax) * (cy - ay) - (by - ay) * (cx - ax);
        let slope = |value: &dyn Fn(&Corner) -> f32| {
            let (start, to_b, to_c) = (value(a), value(b) - value(a), value(c) - value(a));
            let across = (to_b * (cy - ay) - to_c * (by - ay)) / area;
            let down = (to_c * (bx - ax) - to_b * (cx - ax)) / area;
            Slope { start: start - across * ax - down * ay, across, down }
        };
        let colors = || [0, 1, 2, 3].map(|channel| slope(&|corner| f32::from(corner.color.to_array()[channel])));
        // Tâm của điểm đầu tiên trong hoa văn là 0, không phải nửa điểm.
        let place = || [0, 1].map(|axis| slope(&|corner| corner.uv[axis] * texture.size[axis] as f32 - 0.5));
        let one_color = a.color == b.color && b.color == c.color;
        let one_place = a.uv == b.uv && b.uv == c.uv;
        match (one_color, one_place) {
            (true, true) => Self::Flat(tinted(texture.sample(texel(a, texture)), a.color)),
            (false, true) => Self::Shaded(colors(), texture.sample(texel(a, texture))),
            (true, false) => Self::Printed { texture, color: a.color, place: place() },
            (false, false) => Self::Mixed { texture, color: colors(), place: place() },
        }
    }

    fn fill(&self, row: i64, first: i64, line: &mut [u32]) {
        let columns = first..;
        match self {
            Self::Flat(Color32::TRANSPARENT) => {}
            Self::Flat(color) if color.a() == 255 => line.fill(solid(*color)),
            Self::Flat(color) => line.iter_mut().for_each(|pixel| blend(pixel, *color)),
            Self::Shaded(colors, ink) => {
                line.iter_mut().zip(columns).for_each(|(pixel, column)| blend(pixel, tinted(*ink, mixed(colors, column, row))));
            }
            Self::Printed { texture, color, place } => {
                for (pixel, column) in line.iter_mut().zip(columns) {
                    let ink = texture.sample(place.map(|slope| slope.at(column, row)));
                    if ink != Color32::TRANSPARENT {
                        blend(pixel, tinted(ink, *color));
                    }
                }
            }
            Self::Mixed { texture, color, place } => {
                for (pixel, column) in line.iter_mut().zip(columns) {
                    let ink = texture.sample(place.map(|slope| slope.at(column, row)));
                    blend(pixel, tinted(ink, mixed(color, column, row)));
                }
            }
        }
    }
}

fn texel(corner: &Corner, texture: &Texture) -> [f32; 2] {
    [0, 1].map(|axis| corner.uv[axis] * texture.size[axis] as f32 - 0.5)
}

impl Texture {
    /// Màu ở chỗ này. Ra ngoài mép thì lấy màu của mép.
    fn sample(&self, at: [f32; 2]) -> Color32 {
        let pixel = |x: i32, y: i32| {
            let inside = |at: i32, size: usize| at.clamp(0, size as i32 - 1) as usize;
            self.pixels[inside(y, self.size[1]) * self.size[0] + inside(x, self.size[0])]
        };
        if self.sharp {
            let [x, y] = at.map(|at| (at + 0.5).floor() as i32);
            return pixel(x, y);
        }
        let [x, y] = at.map(|at| (at * 256.0).round() as i32);
        let ([x, right], [y, below]) = ([x >> 8, x & 255], [y >> 8, y & 255]);
        // Con chữ luôn được đặt khớp với điểm ảnh, nên gần như lúc nào cũng vào nhánh này.
        if right == 0 && below == 0 {
            return pixel(x, y);
        }
        let four = [pixel(x, y), pixel(x + 1, y), pixel(x, y + 1), pixel(x + 1, y + 1)].map(|color| color.to_array().map(i32::from));
        let weights = [(256 - right) * (256 - below), right * (256 - below), (256 - right) * below, right * below];
        let mean =
            |channel: usize| ((four.iter().zip(weights).map(|(color, weight)| color[channel] * weight).sum::<i32>() + 32768) >> 16) as u8;
        Color32::from_rgba_premultiplied(mean(0), mean(1), mean(2), mean(3))
    }
}

fn mixed(colors: &[Slope; 4], column: i64, row: i64) -> Color32 {
    // Đổi sang số nguyên thì số ngoài khoảng tự dừng ở 0 và 255.
    let [r, g, b, a] = colors.map(|slope| (slope.at(column, row) + 0.5) as u8);
    Color32::from_rgba_premultiplied(r, g, b, a)
}

/// Màu của hoa văn nhân với màu của hình.
fn tinted(ink: Color32, color: Color32) -> Color32 {
    if ink == Color32::WHITE {
        return color;
    }
    let ([r, g, b, a], [tr, tg, tb, ta]) = (color.to_array(), ink.to_array());
    let part = |a: u8, b: u8| portion(u32::from(a) * u32::from(b)) as u8;
    Color32::from_rgba_premultiplied(part(r, tr), part(g, tg), part(b, tb), part(a, ta))
}

/// Chia cho 255 và làm tròn, đúng với mọi tích của hai số 8 bit.
fn portion(product: u32) -> u32 {
    let product = product + 128;
    (product + (product >> 8)) >> 8
}

fn solid(color: Color32) -> u32 {
    u32::from_be_bytes([0, color.r(), color.g(), color.b()])
}

/// Đặt màu lên trên điểm đã có. Màu của egui đã nhân sẵn với độ đục.
fn blend(pixel: &mut u32, color: Color32) {
    let rest = 255 - u32::from(color.a());
    if rest == 0 {
        *pixel = solid(color);
        return;
    }
    // Tính đỏ và lam một lượt, vì giữa chúng còn trống tám bit.
    let red_blue = (*pixel & 0x00ff_00ff) * rest + 0x0080_0080;
    let red_blue = ((red_blue + ((red_blue >> 8) & 0x00ff_00ff)) >> 8) & 0x00ff_00ff;
    let green = portion(((*pixel >> 8) & 0xff) * rest) << 8;
    let [_, r, g, b] = (red_blue | green).to_be_bytes();
    // Màu cộng thêm ánh sáng của egui có thể vượt quá trắng.
    *pixel = u32::from_be_bytes([0, r.saturating_add(color.r()), g.saturating_add(color.g()), b.saturating_add(color.b())]);
}

#[cfg(test)]
mod tests {
    use super::*;
    use egui::epaint::{ColorImage, ImageDelta, Mesh};
    use egui::{Pos2, TextureOptions, pos2};

    const INK: TextureId = TextureId::Managed(0);

    /// Hoa văn 2 × 1: điểm đầu trắng, điểm sau trong suốt.
    fn textures() -> Textures {
        let mut delta = TexturesDelta::default();
        let image = ColorImage::new([2, 1], vec![Color32::WHITE, Color32::TRANSPARENT]);
        delta.push(INK, ImageDelta::full(image, TextureOptions::LINEAR));
        let mut textures = Textures::default();
        textures.update(&delta);
        delta.clear();
        textures
    }

    fn polygon(points: &[Pos2], color: Color32, clip: Rect) -> ClippedPrimitive {
        let mut mesh = Mesh::with_texture(INK);
        mesh.vertices.extend(points.iter().map(|pos| Vertex { pos: *pos, uv: pos2(0.25, 0.5), color }));
        (1..points.len() as u32 - 1).for_each(|next| mesh.add_triangle(0, next, next + 1));
        ClippedPrimitive { clip_rect: clip, primitive: Primitive::Mesh(mesh) }
    }

    fn rows(shapes: &[ClippedPrimitive], scale: f32, [width, height]: [usize; 2]) -> Vec<Vec<u32>> {
        let mut pixels = vec![1; width * height];
        paint(&textures(), shapes, scale, Color32::BLACK, width, &mut pixels);
        pixels.chunks(width).map(<[u32]>::to_vec).collect()
    }

    fn corners(area: Rect) -> [Pos2; 4] {
        [area.left_top(), area.right_top(), area.right_bottom(), area.left_bottom()]
    }

    fn area(left: f32, top: f32, right: f32, bottom: f32) -> Rect {
        Rect::from_min_max(pos2(left, top), pos2(right, bottom))
    }

    #[test]
    fn covers_exactly_the_pixels_whose_centre_is_inside() {
        let red = Color32::from_rgb(200, 10, 20);
        let shape = polygon(&corners(area(1.0, 0.6, 3.4, 2.4)), red, Rect::EVERYTHING);
        let (r, o) = (0xc80a14, 0);
        assert_eq!(rows(&[shape], 1.0, [5, 4]), [[o, o, o, o, o], [o, r, r, o, o], [o, o, o, o, o], [o, o, o, o, o]]);
    }

    #[test]
    fn stays_inside_the_clip_and_follows_the_scale() {
        let green = Color32::from_rgb(0, 255, 0);
        let shape = polygon(&corners(area(-1e6, -1e6, 1e6, 1e6)), green, area(0.5, 0.5, 1.5, 1.0));
        let (g, o) = (0x00ff00, 0);
        assert_eq!(rows(&[shape], 2.0, [4, 3]), [[o, o, o, o], [o, g, g, o], [o, o, o, o]]);
    }

    /// Các tam giác xoè ra từ một góc, theo cả hai chiều. Màu trong mà bị tô hai lần, hoặc bỏ sót, thì thấy ngay.
    #[test]
    fn shared_edges_are_painted_once() {
        let half = Color32::from_rgba_premultiplied(100, 100, 100, 128);
        let mut points = vec![pos2(3.0, 2.0), pos2(27.5, 4.5), pos2(36.0, 13.0), pos2(30.5, 30.5), pos2(12.0, 36.5), pos2(2.5, 21.0)];
        for _ in 0..2 {
            let mut seen: Vec<u32> = rows(&[polygon(&points, half, Rect::EVERYTHING)], 1.0, [40, 40]).concat();
            assert!(seen.iter().filter(|pixel| **pixel != 0).count() > 600);
            seen.sort_unstable();
            seen.dedup();
            assert_eq!(seen, [0, 0x646464]);
            points[1..].reverse();
        }
    }

    #[test]
    fn see_through_colors_mix_with_what_is_below() {
        let all = corners(area(0.0, 0.0, 1.0, 1.0));
        let shapes = [
            polygon(&all, Color32::from_rgb(255, 100, 0), Rect::EVERYTHING),
            polygon(&all, Color32::from_rgba_premultiplied(0, 50, 128, 128), Rect::EVERYTHING),
        ];
        assert_eq!(rows(&shapes, 1.0, [1, 1]), [[0x7f6480]]);
        // Màu chỉ thêm ánh sáng, độ đục bằng 0, không được tràn sang màu bên cạnh.
        let light = Color32::from_rgba_premultiplied(200, 200, 200, 0);
        assert_eq!(rows(&[shapes[0].clone(), polygon(&all, light, Rect::EVERYTHING)], 1.0, [1, 1]), [[0xffffc8]]);
    }

    #[test]
    fn texture_is_smoothed_between_its_pixels() {
        let mut shape = polygon(&corners(area(0.0, 0.0, 4.0, 1.0)), Color32::WHITE, Rect::EVERYTHING);
        let Primitive::Mesh(mesh) = &mut shape.primitive else { unreachable!() };
        mesh.vertices.iter_mut().for_each(|corner| corner.uv = pos2(corner.pos.x / 4.0, corner.pos.y));
        assert_eq!(rows(&[shape], 1.0, [4, 1]), [[0xffffff, 0xbfbfbf, 0x404040, 0]]);
    }

    #[test]
    fn part_of_a_texture_can_change() {
        let mut textures = textures();
        let mut delta = TexturesDelta::default();
        delta.push(INK, ImageDelta::partial([1, 0], ColorImage::new([1, 1], vec![Color32::RED]), TextureOptions::LINEAR));
        textures.update(&delta);
        assert_eq!(textures.0[&INK].pixels, [Color32::WHITE, Color32::RED]);
        delta.clear();
        delta.free(INK);
        textures.free(&delta);
        assert!(textures.0.is_empty());
        delta.clear();
    }

    /// Hình lớn được chia cho nhiều luồng; chỗ giáp nhau không được lộ ra.
    #[test]
    fn sharing_the_work_changes_nothing() {
        let color = Color32::from_rgba_premultiplied(90, 20, 60, 100);
        let shapes: Vec<_> = (0..60)
            .map(|index| {
                let at = |turn: f32| pos2(450.0 + 400.0 * (index as f32 * turn).sin(), 300.0 + 290.0 * (index as f32 * turn * 1.7).cos());
                polygon(&[at(1.0), at(2.3), at(3.1)], color, Rect::EVERYTHING)
            })
            .collect();
        let (width, height) = (900, 600);
        let whole = rows(&shapes, 1.0, [width, height]);
        let mut alone = vec![0; width * height];
        let mut band = Band { rows: 0..height, width, pixels: &mut alone };
        shapes.iter().for_each(|shape| band.draw(&textures(), shape, 1.0));
        assert!(whole.concat() == alone);
    }

    #[test]
    fn dividing_by_255_is_exact() {
        assert!((0..=255 * 255).all(|product| portion(product) == (product as f32 / 255.0).round() as u32));
    }
}
