//! Trang Tổng quan chấm mỗi số đo vào một trong bốn mức, theo mức đã đặt cho từng đích ở trang Cảnh báo.

use super::theme::{SMALL, bold};
use crate::alert::Rules;
use crate::stats::HopStats;
use crate::tr;
use egui::{Color32, Rect, Response, Role, Sense, Ui, WidgetInfo, vec2};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Grade {
    Good,
    Watch,
    Poor,
    /// Không có trả lời để mà chấm.
    Silent,
}

/// Màu riêng của trang này cho hop đổi đường. Màu hổ phách dùng ở các trang khác quá giống màu vàng của [`Grade::Watch`].
pub const DETOUR: Color32 = Color32::from_rgb(0x7b, 0x3f, 0xb5);

impl Grade {
    pub const ALL: [Self; 4] = [Self::Good, Self::Watch, Self::Poor, Self::Silent];

    pub fn name(self) -> &'static str {
        match self {
            Self::Good => tr!("Tốt", "Good"),
            Self::Watch => tr!("Cần chú ý", "Watch"),
            Self::Poor => tr!("Kém", "Poor"),
            Self::Silent => tr!("Không phản hồi", "No reply"),
        }
    }

    /// Màu nền và màu chữ. Chữ trên mọi nền này đều đủ đậm để đọc, ở nền sáng lẫn nền tối.
    pub fn colors(self) -> (Color32, Color32) {
        match self {
            Self::Good => (Color32::from_rgb(0x1a, 0x7f, 0x4b), Color32::WHITE),
            Self::Watch => (Color32::from_rgb(0xf2, 0xb8, 0x24), Color32::from_rgb(0x1d, 0x16, 0x00)),
            Self::Poor => (Color32::from_rgb(0xc5, 0x28, 0x3d), Color32::WHITE),
            Self::Silent => (Color32::from_rgb(0x66, 0x73, 0x7a), Color32::WHITE),
        }
    }

    /// Đỏ khi chạm mức, vàng từ nửa mức.
    pub fn of_latency(us: Option<u32>, rules: &Rules) -> Self {
        let limit = u64::from(rules.slow.value) * 1000;
        match us.map(u64::from) {
            None => Self::Silent,
            Some(us) if us >= limit => Self::Poor,
            Some(us) if us * 2 >= limit => Self::Watch,
            Some(_) => Self::Good,
        }
    }

    /// `loss` từ 0 tới 1. Đỏ khi chạm mức, vàng ngay khi có mất.
    pub fn of_loss(loss: f32, rules: &Rules) -> Self {
        if loss * 100.0 >= rules.loss.value as f32 && loss > 0.0 {
            Self::Poor
        } else if loss > 0.0 {
            Self::Watch
        } else {
            Self::Good
        }
    }
}

/// Mức của ba ô trong một hàng. `None` là không tô: hop này xấu nhưng các hop sau vẫn tốt, nên chỉ riêng router đó
/// ít trả lời ping hoặc trả lời chậm, đường truyền không hỏng.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Cells {
    pub loss: Option<Grade>,
    pub last: Option<Grade>,
    pub avg: Option<Grade>,
}

impl Cells {
    pub fn is_only_here(&self) -> bool {
        [self.loss, self.last, self.avg].contains(&None)
    }
}

/// `stats[0]` là hop 1.
pub fn cells(stats: &[HopStats], rules: &Rules) -> Vec<Cells> {
    let (mut loss, mut last, mut avg) = (1.0_f32, None, None);
    // Mức thấp nhất từ hop này tới đích là phần xấu thật sự kéo dài tới đích.
    let lower = |floor: &mut Option<u32>, value: Option<u32>| *floor = [*floor, value].into_iter().flatten().min();
    let grade = |own: Grade, carried: Grade| (own == carried).then_some(own);
    let mut cells: Vec<_> = stats
        .iter()
        .rev()
        .map(|hop| {
            if hop.avg_us.is_none() {
                return Cells { loss: Some(Grade::Silent), last: Some(Grade::Silent), avg: Some(Grade::Silent) };
            }
            loss = loss.min(hop.loss());
            lower(&mut last, hop.last_us);
            lower(&mut avg, hop.avg_us);
            let latency = |own: Option<u32>, carried| {
                if own.is_none() { Some(Grade::Silent) } else { grade(Grade::of_latency(own, rules), Grade::of_latency(carried, rules)) }
            };
            Cells {
                loss: grade(Grade::of_loss(hop.loss(), rules), Grade::of_loss(loss, rules)),
                last: latency(hop.last_us, last),
                avg: latency(hop.avg_us, avg),
            }
        })
        .collect();
    cells.reverse();
    cells
}

/// Nhãn bo tròn, tô màu theo mức.
pub fn pill(ui: &mut Ui, text: &str, grade: Grade) -> Response {
    let (fill, ink) = grade.colors();
    let galley = ui.painter().layout_no_wrap(text.to_owned(), bold(SMALL), ink);
    let (rect, response) = ui.allocate_exact_size(vec2(galley.size().x + 18.0, 20.0), Sense::hover());
    response.widget_info(|| WidgetInfo::labeled(Role::Label, true, text));
    ui.painter().rect_filled(rect, 10.0, fill);
    ui.painter().galley(Rect::from_center_size(rect.center(), galley.size()).min, galley, ink);
    response
}

#[cfg(test)]
mod tests {
    use super::*;

    fn stats(lost: u32, ms: Option<u32>) -> HopStats {
        let us = ms.map(|ms| ms * 1000);
        HopStats { sent: 100, lost, last_us: us, avg_us: us, ..HopStats::default() }
    }

    #[test]
    fn levels_come_from_the_rules_of_the_target() {
        let rules = Rules::default();
        let latency = |ms: u32| Grade::of_latency(Some(ms * 1000), &rules);
        assert_eq!([latency(74), latency(75), latency(149), latency(150)], [Grade::Good, Grade::Watch, Grade::Watch, Grade::Poor]);
        assert_eq!(Grade::of_latency(None, &rules), Grade::Silent);
        let loss = |loss| Grade::of_loss(loss, &rules);
        assert_eq!([loss(0.0), loss(0.01), loss(0.099), loss(0.1)], [Grade::Good, Grade::Watch, Grade::Watch, Grade::Poor]);
    }

    #[test]
    fn trouble_of_one_router_is_not_coloured() {
        let (good, poor, silent) = (Some(Grade::Good), Some(Grade::Poor), Some(Grade::Silent));
        let found =
            cells(&[stats(0, Some(1)), stats(27, Some(12)), stats(0, Some(400)), stats(100, None), stats(0, Some(18))], &Rules::default());
        assert_eq!(found[0], Cells { loss: good, last: good, avg: good });
        assert_eq!(found[1], Cells { loss: None, last: good, avg: good }, "router lười trả lời");
        assert_eq!(found[2], Cells { loss: good, last: None, avg: None }, "router trả lời chậm");
        assert_eq!(found[3], Cells { loss: silent, last: silent, avg: silent });
        let found = cells(&[stats(0, Some(1)), stats(20, Some(200)), stats(100, None), stats(25, Some(210))], &Rules::default());
        assert_eq!(found[1], Cells { loss: poor, last: poor, avg: poor }, "hỏng tới tận đích");
    }

    #[test]
    fn text_on_every_colour_is_readable() {
        let light = |color: Color32| {
            let part = |value: u8| {
                let value = f32::from(value) / 255.0;
                if value <= 0.04045 { value / 12.92 } else { ((value + 0.055) / 1.055).powf(2.4) }
            };
            0.2126 * part(color.r()) + 0.7152 * part(color.g()) + 0.0722 * part(color.b()) + 0.05
        };
        for (fill, ink) in Grade::ALL.map(Grade::colors).into_iter().chain([(DETOUR, Color32::WHITE)]) {
            let (fill, ink) = (light(fill), light(ink));
            assert!(fill.max(ink) / fill.min(ink) >= 4.5);
        }
    }
}
