//! Dựng tờ báo cáo thành hình ở ngoài màn hình, và lưu thành tệp PNG.

use super::raster::{self, Textures};
use super::sheet::{self, Sheet};
use super::theme;
use crate::report::file;
use egui::{Color32, ColorImage, Context, Pos2, RawInput, Rect, Theme, ViewportId, vec2};
use std::fs::File;
use std::io::{self, BufWriter};
use std::path::{Path, PathBuf};
use std::process::Command;

/// Nét gấp đôi, để phóng to hay in ra vẫn rõ.
const SCALE: f32 = 2.0;
/// Mỗi chiều của hình không dài quá chừng này điểm.
const LONGEST: u32 = 8192;

pub fn draw(sheet: &Sheet) -> ColorImage {
    let ctx = Context::default();
    theme::install(&ctx);
    // Hình để in hoặc gửi cho người khác, nên luôn là nền trắng.
    ctx.set_theme(Theme::Light);
    let lay_out = |height: f32, scale: f32| {
        let screen = Rect::from_min_size(Pos2::ZERO, vec2(sheet::WIDTH, height));
        let mut input = RawInput { screen_rect: Some(screen), max_texture_side: Some(LONGEST as usize), ..RawInput::default() };
        input.viewports.entry(ViewportId::ROOT).or_default().native_pixels_per_point = Some(scale);
        let mut used = 0.0;
        let output = ctx.run_ui(input, |ui| used = sheet::show(ui, sheet));
        (output, used)
    };
    // Cao bao nhiêu thì phải xếp thử mới biết, và bảng chỉ biết bề rộng của cột sau lần xếp đầu.
    let (first, _) = lay_out(10_000.0, SCALE);
    let (second, height) = lay_out(10_000.0, SCALE);
    let height = height.ceil();
    let scale = SCALE.min(LONGEST as f32 / height);
    let (mut last, _) = lay_out(height, scale);
    let mut textures = first.textures_delta;
    textures.append(second.textures_delta);
    textures.append(std::mem::take(&mut last.textures_delta));
    last.textures_delta = textures;
    let size = [sheet::WIDTH, height].map(|side| (side * scale).round() as usize);
    let mut textures = Textures::default();
    textures.update(&last.textures_delta);
    // egui đòi phải nói rõ là đã dùng xong.
    last.textures_delta.clear();
    let shapes = ctx.tessellate(last.shapes, scale);
    let mut pixels = vec![0; size[0] * size[1]];
    raster::paint(&textures, &shapes, scale, Color32::WHITE, size[0], &mut pixels);
    let colors = pixels.into_iter().map(|pixel| {
        let [_, r, g, b] = pixel.to_be_bytes();
        Color32::from_rgb(r, g, b)
    });
    ColorImage::new(size, colors.collect())
}

/// Thu còn một nửa, để hình xem trước không bị răng cưa.
pub fn halved(image: &ColorImage) -> ColorImage {
    let [width, height] = [image.width(), image.height()];
    let pixel = |x: usize, y: usize| image[(x.min(width - 1), y.min(height - 1))];
    let blend = |x: usize, y: usize| {
        let four = [pixel(x, y), pixel(x + 1, y), pixel(x, y + 1), pixel(x + 1, y + 1)];
        let mean = |channel: fn(&Color32) -> u8| (four.iter().map(|pixel| u16::from(channel(pixel))).sum::<u16>() / 4) as u8;
        Color32::from_rgb(mean(Color32::r), mean(Color32::g), mean(Color32::b))
    };
    let size = [width.div_ceil(2), height.div_ceil(2)];
    let pixels = (0..size[1]).flat_map(|y| (0..size[0]).map(move |x| (2 * x, 2 * y))).map(|(x, y)| blend(x, y));
    ColorImage::new(size, pixels.collect())
}

/// Ghi thành tệp PNG trong `folder`. Trả về đường dẫn của tệp.
pub fn save(image: &ColorImage, folder: &Path, name: &str) -> Result<PathBuf, String> {
    file::save(folder, name, "png", |file| encode(image, file))
}

fn encode(image: &ColorImage, file: &mut File) -> Result<(), png::EncodingError> {
    let mut encoder = png::Encoder::new(BufWriter::new(file), image.width() as u32, image.height() as u32);
    encoder.set_color(png::ColorType::Rgb);
    encoder.set_depth(png::BitDepth::Eight);
    let mut writer = encoder.write_header()?;
    writer.write_image_data(&image.pixels().iter().flat_map(|pixel| [pixel.r(), pixel.g(), pixel.b()]).collect::<Vec<u8>>())?;
    writer.finish()
}

/// Mở thư mục chứa tệp này.
pub fn reveal(path: &Path) -> io::Result<()> {
    #[cfg(windows)]
    let mut command = {
        use std::os::windows::process::CommandExt;
        // Chỉ nêu tên thì Windows tìm trong thư mục của chương trình trước, mà chương trình thường nằm ở Downloads, nơi có thể
        // có một `explorer.exe` giả.
        let windows = std::env::var_os("SystemRoot").map_or_else(|| PathBuf::from(r"C:\Windows"), PathBuf::from);
        let mut command = Command::new(windows.join("explorer.exe"));
        command.raw_arg(format!("/select,\"{}\"", path.display()));
        command
    };
    #[cfg(not(windows))]
    let mut command = {
        let mut command = Command::new("xdg-open");
        command.arg(path.parent().unwrap_or(path));
        command
    };
    let mut opened = command.spawn()?;
    // Có người đợi thì tiến trình đã xong mới được dọn đi.
    std::thread::spawn(move || opened.wait());
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::fs;

    fn checkered() -> ColorImage {
        let pixel = |index: usize| if index.is_multiple_of(2) { Color32::from_rgb(200, 100, 0) } else { Color32::BLACK };
        ColorImage::new([5, 3], (0..15).map(pixel).collect())
    }

    fn read(path: &Path) -> (u32, u32, Vec<u8>) {
        let mut reader = png::Decoder::new(io::BufReader::new(File::open(path).unwrap())).read_info().unwrap();
        let mut bytes = vec![0; reader.output_buffer_size().unwrap()];
        let frame = reader.next_frame(&mut bytes).unwrap();
        (frame.width, frame.height, bytes)
    }

    #[test]
    fn file_names_never_collide() {
        let dir = tempfile::tempdir().unwrap();
        let folder = dir.path().join("Ảnh/HopRe");
        let names = [(); 3].map(|()| save(&checkered(), &folder, "a:b 2026-12-26").unwrap());
        assert_eq!(names, ["a_b 2026-12-26.png", "a_b 2026-12-26 (2).png", "a_b 2026-12-26 (3).png"].map(|name| folder.join(name)));
        let (width, height, bytes) = read(&names[2]);
        assert_eq!((width, height, &bytes[..6]), (5, 3, &[200, 100, 0, 0, 0, 0][..]));
    }

    #[test]
    fn unwritable_folder_is_named() {
        let dir = tempfile::tempdir().unwrap();
        let blocked = dir.path().join("tệp");
        fs::write(&blocked, "không phải thư mục").unwrap();
        let reason = save(&checkered(), &blocked, "a").unwrap_err();
        assert!(reason.contains(&blocked.display().to_string()), "{reason}");
    }

    #[cfg(target_os = "linux")]
    #[test]
    fn full_disk_is_noticed() {
        let full = File::options().write(true).open("/dev/full").unwrap();
        assert!(encode(&checkered(), &mut { full }).is_err());
    }

    #[test]
    fn half_size_keeps_the_edges() {
        let half = halved(&checkered());
        assert_eq!((half.width(), half.height()), (3, 2));
        assert_eq!(half[(0, 0)], Color32::from_rgb(100, 50, 0));
        assert_eq!(half[(2, 1)], Color32::from_rgb(200, 100, 0), "cột và hàng lẻ cuối cùng vẫn còn");
    }
}
