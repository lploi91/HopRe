//! Màu, chữ và kiểu dáng chung.
//!
//! Màu theo biển báo giao thông, mỗi màu chỉ mang một nghĩa: xanh (biển chỉ dẫn) là độ trễ, hổ phách
//! (biển đường vòng) là đổi đường, đỏ (biển cấm) là mất gói. Người mù màu cũng phân biệt được ba màu này,
//! trên cả nền sáng lẫn nền tối.

use egui::{
    Color32, Context, CornerRadius, FontData, FontDefinitions, FontFamily, FontId, Shadow, Stroke, TextStyle, Theme, Ui, Visuals, vec2,
};
use std::sync::Arc;

pub struct Palette {
    pub surface: Color32,
    /// Nền của cột bên và khu so sánh.
    pub side: Color32,
    pub ink: Color32,
    pub muted: Color32,
    /// Đường kẻ và lưới.
    pub line: Color32,
    pub hover: Color32,
    pub selected: Color32,
    pub latency: Color32,
    pub detour: Color32,
    pub loss: Color32,
    pub good: Color32,
}

const LIGHT: Palette = Palette {
    surface: rgb(0xffffff),
    side: rgb(0xf3f5f7),
    ink: rgb(0x191919),
    muted: rgb(0x666666),
    line: rgb(0xe1e5e9),
    hover: rgb(0xe9edf1),
    selected: rgb(0xdbe9fb),
    latency: rgb(0x257de0),
    detour: rgb(0xe09600),
    loss: rgb(0xdc3c3d),
    good: rgb(0x0aac23),
};

const DARK: Palette = Palette {
    surface: rgb(0x191919),
    side: rgb(0x212427),
    ink: rgb(0xefefef),
    muted: rgb(0x9c9c9c),
    line: rgb(0x34383c),
    hover: rgb(0x2b2f33),
    selected: rgb(0x1b3350),
    latency: rgb(0x338ced),
    detour: rgb(0xd28e05),
    loss: rgb(0xdc3c3d),
    good: rgb(0x0aac23),
};

const fn rgb(hex: u32) -> Color32 {
    Color32::from_rgb((hex >> 16) as u8, (hex >> 8) as u8, hex as u8)
}

pub fn palette(ui: &Ui) -> &'static Palette {
    if ui.visuals().dark_mode { &DARK } else { &LIGHT }
}

/// Vẽ viền cho các ô gõ chữ và ô đánh dấu nằm trong `add`: ở trang nền trắng thì không có viền là không thấy ô.
pub fn outlined<R>(ui: &mut Ui, add: impl FnOnce(&mut Ui) -> R) -> R {
    let palette = palette(ui);
    let outline = |ui: &mut Ui| {
        let widgets = &mut ui.visuals_mut().widgets;
        for widget in [&mut widgets.inactive, &mut widgets.hovered] {
            (widget.bg_fill, widget.bg_stroke) = (palette.surface, Stroke::new(1.0, palette.muted));
            widget.fg_stroke.width = 2.0;
        }
        add(ui)
    };
    ui.scope(outline).inner
}

/// Cỡ chữ chính và cỡ chữ phụ.
pub const BODY: f32 = 14.0;
pub const SMALL: f32 = 12.5;

pub fn regular(size: f32) -> FontId {
    FontId::proportional(size)
}

pub fn bold(size: f32) -> FontId {
    FontId::new(size, bold_family())
}

fn bold_family() -> FontFamily {
    FontFamily::Name("đậm".into())
}

pub fn install(ctx: &Context) {
    ctx.set_fonts(fonts());
    for (theme, palette) in [(Theme::Light, &LIGHT), (Theme::Dark, &DARK)] {
        ctx.set_visuals_of(theme, visuals(theme, palette));
        ctx.style_mut_of(theme, |style| {
            style.text_styles = [
                (TextStyle::Small, regular(SMALL)),
                (TextStyle::Body, regular(BODY)),
                (TextStyle::Button, regular(BODY)),
                (TextStyle::Heading, bold(20.0)),
                (TextStyle::Monospace, regular(BODY)),
            ]
            .into();
            style.spacing.item_spacing = vec2(8.0, 6.0);
            style.spacing.button_padding = vec2(10.0, 5.0);
            style.spacing.interact_size.y = 28.0;
            // Thanh cuộn luôn hiện mờ, để biết là còn nội dung bị khuất.
            style.spacing.scroll.dormant_handle_opacity = 0.35;
            style.interaction.selectable_labels = false;
        });
    }
}

/// Asap có đủ dấu tiếng Việt, và mọi chữ số rộng bằng nhau nên các cột số luôn thẳng hàng.
fn fonts() -> FontDefinitions {
    let mut fonts = FontDefinitions::default();
    let fallback = fonts.families[&FontFamily::Proportional].clone();
    for (name, weight, family) in [("asap", 420.0, FontFamily::Proportional), ("asap-dam", 620.0, bold_family())] {
        let mut data = FontData::from_static(include_bytes!("../../assets/fonts/Asap.ttf"));
        data.tweak.coords.push(b"wght", weight);
        fonts.font_data.insert(name.into(), Arc::new(data));
        fonts.families.insert(family, [vec![name.into()], fallback.clone()].concat());
    }
    fonts
}

fn visuals(theme: Theme, palette: &Palette) -> Visuals {
    let mut visuals = theme.default_visuals();
    visuals.panel_fill = palette.surface;
    visuals.window_fill = palette.surface;
    visuals.window_stroke = Stroke::new(1.0, palette.line);
    visuals.window_corner_radius = CornerRadius::same(8);
    visuals.window_shadow = Shadow { offset: [0, 6], blur: 24, spread: 0, color: Color32::from_black_alpha(50) };
    visuals.menu_corner_radius = CornerRadius::same(6);
    visuals.popup_shadow = Shadow { offset: [0, 3], blur: 10, spread: 0, color: Color32::from_black_alpha(40) };
    visuals.extreme_bg_color = palette.surface;
    visuals.weak_text_color = Some(palette.muted);
    visuals.error_fg_color = palette.loss;
    visuals.selection.bg_fill = palette.selected;
    visuals.selection.stroke = Stroke::new(1.5, if visuals.dark_mode { rgb(0xb6d5f8) } else { rgb(0x1757ac) });

    let pressed = if visuals.dark_mode { rgb(0x3b4146) } else { rgb(0xd5dce3) };
    let widgets = &mut visuals.widgets;
    widgets.noninteractive.bg_stroke = Stroke::new(1.0, palette.line);
    widgets.noninteractive.fg_stroke = Stroke::new(1.0, palette.ink);
    for (widget, fill, border) in [
        (&mut widgets.inactive, palette.hover, Stroke::NONE),
        (&mut widgets.hovered, pressed, Stroke::NONE),
        (&mut widgets.open, pressed, Stroke::NONE),
        // egui cũng dùng kiểu này cho nút đang được chọn bằng bàn phím, nên phải có viền rõ.
        (&mut widgets.active, pressed, Stroke::new(1.5, palette.latency)),
    ] {
        widget.bg_fill = fill;
        widget.weak_bg_fill = fill;
        widget.bg_stroke = border;
        widget.fg_stroke = Stroke::new(1.0, palette.ink);
        widget.corner_radius = CornerRadius::same(5);
        widget.expansion = 0.0;
    }
    visuals
}
