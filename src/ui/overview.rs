//! Trang Tổng quan: mọi đích cùng lúc, mỗi đích một thẻ.

use super::card::{Act, Card, Detours, is_change};
use super::grade::{Grade, pill};
use super::graph::Subject;
use super::theme::{Palette, palette};
use crate::format::DAY;
use crate::model::Millis;
use crate::monitor::{Monitor, State};
use crate::{tr, trf};
use egui::{
    Align, Button, CentralPanel, ComboBox, Frame, Layout, Margin, Painter, Rect, RichText, Role, ScrollArea, Ui, Vec2, WidgetInfo, vec2,
};
use std::collections::HashMap;

/// Tên của phần cần nhớ trong bảng lựa chọn.
pub const SETTING: &str = "tổng quan";

const MOST_COLUMNS: usize = 4;
/// Hẹp hơn nữa thì địa chỉ bị cắt mất phần lớn.
const LEAST_WIDTH: f32 = 300.0;
const DETOURS: [Detours; 3] = [Detours::Marked, Detours::Hidden, Detours::Only];

fn name(detours: Detours) -> &'static str {
    match detours {
        Detours::Marked => tr!("Đánh dấu hop đã đổi", "Mark changed hops"),
        Detours::Hidden => tr!("Ẩn thay đổi", "Hide changes"),
        Detours::Only => tr!("Chỉ hop đã đổi", "Changed hops only"),
    }
}

#[derive(Debug)]
pub struct Overview {
    /// Số cột ở cách xem thường, rồi ở chế độ 2 dòng.
    columns: [usize; 2],
    /// Chế độ 2 dòng: ẩn cột bên trái, cửa sổ chứa vừa hai hàng thẻ. Hợp để mở cả ngày trên màn hình lớn.
    wall: bool,
    detours: Detours,
    /// Dấu đổi đường trước lúc này đã được bỏ.
    since: Millis,
    /// Hop đang vẽ đồ thị của từng đích. Không có là vẽ đích.
    picked: HashMap<i64, Subject>,
    remembered: String,
}

impl Overview {
    pub fn open(remembered: Option<&String>) -> Self {
        let fresh = || Self {
            columns: [2, MOST_COLUMNS],
            wall: false,
            detours: Detours::Marked,
            since: 0,
            picked: HashMap::new(),
            remembered: String::new(),
        };
        remembered.and_then(|text| Self::decode(text)).unwrap_or_else(fresh)
    }

    pub fn is_wall(&self) -> bool {
        self.wall
    }

    /// Hai số cột, chế độ 2 dòng, cách hiện đổi đường, lúc đặt lại dấu: `2 4 0 0 1766800000000`.
    fn encode(&self) -> String {
        let detours = DETOURS.iter().position(|detours| *detours == self.detours).unwrap_or(0);
        format!("{} {} {} {detours} {}", self.columns[0], self.columns[1], u8::from(self.wall), self.since)
    }

    fn decode(text: &str) -> Option<Self> {
        let [plain, wall, is_wall, detours, since] = text.split(' ').collect::<Vec<_>>().try_into().ok()?;
        let columns = |text: &str| text.parse().ok().filter(|count| (1..=MOST_COLUMNS).contains(count));
        Some(Self {
            columns: [columns(plain)?, columns(wall)?],
            wall: is_wall == "1",
            detours: *DETOURS.get(detours.parse::<usize>().ok()?)?,
            since: since.parse().ok()?,
            picked: HashMap::new(),
            remembered: text.to_owned(),
        })
    }

    pub fn show(&mut self, ui: &mut Ui, monitor: &Monitor, state: &State, now: Millis) -> Option<Act> {
        self.picked.retain(|id, _| state.target(*id).is_some());
        let (margin, gap) = if self.wall { (Margin::symmetric(8, 6), 6.0) } else { (Margin::symmetric(16, 12), 12.0) };
        let body = Frame::new().fill(palette(ui).surface).inner_margin(margin);
        let act = CentralPanel::default().frame(body).show(ui, |ui| {
            let fitting = (((ui.available_width() + gap) / (LEAST_WIDTH + gap)) as usize).clamp(1, MOST_COLUMNS);
            // Đồng hồ từng chạy sai về phía trước thì lúc đặt lại dấu nằm ở tương lai.
            self.since = self.since.min(now);
            let since = self.since.max(now - DAY);
            let is_marked = state.targets.iter().flat_map(|target| &target.routes).any(|row| is_change(row, since));
            self.controls(ui, fitting, is_marked, now);
            ui.add_space(4.0);
            self.grid(ui, monitor, state, fitting, gap, since, now)
        });
        let encoded = self.encode();
        if encoded != self.remembered {
            monitor.remember(SETTING, encoded.clone());
            self.remembered = encoded;
        }
        act.inner
    }

    fn controls(&mut self, ui: &mut Ui, fitting: usize, is_marked: bool, now: Millis) {
        if !self.wall {
            ui.horizontal(|ui| {
                ui.heading(tr!("Tổng quan", "Overview"));
                ui.label(RichText::new(tr!("10 phút gần nhất", "last 10 minutes")).small().weak());
                ui.with_layout(Layout::right_to_left(Align::Center), |ui| self.wall_switch(ui));
            });
        }
        ui.horizontal_wrapped(|ui| {
            if self.wall {
                self.wall_switch(ui);
                ui.add_space(6.0);
            }
            let columns = &mut self.columns[usize::from(self.wall)];
            ui.label(tr!("Số cột", "Columns"));
            ui.scope(|ui| {
                ui.spacing_mut().item_spacing.x = 2.0;
                for count in 1..=MOST_COLUMNS {
                    let is_chosen = (*columns).min(fitting) == count;
                    let button = ui.add_enabled(count <= fitting, Button::selectable(is_chosen, count.to_string()));
                    button.widget_info(|| WidgetInfo::selected(Role::RadioButton, count <= fitting, is_chosen, trf!("{count} cột", "{count} columns")));
                    if button.on_disabled_hover_text(tr!("Cửa sổ chưa đủ rộng", "The window is not wide enough")).clicked() {
                        *columns = count;
                    }
                }
            });
            ui.add_space(6.0);
            ui.label(tr!("Đổi đường", "Route changes"));
            let choices = ComboBox::from_id_salt("đổi đường").width(170.0).selected_text(name(self.detours)).show_ui(ui, |ui| {
                for detours in DETOURS {
                    ui.selectable_value(&mut self.detours, detours, name(detours));
                }
            });
            choices.response.widget_info(|| WidgetInfo::labeled(Role::ComboBox, true, trf!("Đổi đường: {}", "Route changes: {}", name(self.detours))));
            choices.response.on_hover_text(tr!("Các lần đổi đường trong 24 giờ qua", "Route changes in the last 24 hours"));
            let reset = ui.add_enabled(is_marked && self.detours != Detours::Hidden, Button::new(tr!("Đặt lại dấu", "Reset marks")));
            if reset
                .on_hover_text(tr!("Bỏ mọi dấu đang có, chỉ đánh dấu những lần đổi từ bây giờ. Lịch sử vẫn còn ở trang của từng đích.", "Clears all current marks and only marks changes from now on. The history stays on the page of each target."))
                .clicked()
            {
                self.since = now;
            }
            ui.add_space(6.0);
            // Bốn nhãn chú thích luôn đứng cùng một dòng.
            if ui.available_size_before_wrap().x < 300.0 {
                ui.end_row();
            }
            for grade in Grade::ALL {
                pill(ui, grade.name(), grade).on_hover_text(
                    tr!("Đỏ khi chạm mức đặt cho từng đích ở trang Cảnh báo. Độ trễ vàng từ nửa mức, mất gói vàng ngay khi có mất.", "Red at the limit set for each target on the Alerts page. Latency turns yellow from half the limit, packet loss as soon as there is any."),
                );
            }
        });
    }

    fn wall_switch(&mut self, ui: &mut Ui) {
        let (name, hint) = if self.wall {
            (tr!("Thoát chế độ 2 dòng", "Exit two-row mode"), tr!("Hiện lại cột bên trái", "Show the left column again"))
        } else {
            (
                tr!("Chế độ 2 dòng", "Two-row mode"),
                tr!(
                    "Ẩn cột bên trái, thu gọn thẻ cho vừa hai hàng trong cửa sổ",
                    "Hide the left column and shrink the cards so that two rows fit in the window"
                ),
            )
        };
        if ui.button(name).on_hover_text(hint).clicked() {
            self.wall = !self.wall;
        }
    }

    #[expect(clippy::too_many_arguments)]
    fn grid(&mut self, ui: &mut Ui, monitor: &Monitor, state: &State, fitting: usize, gap: f32, since: Millis, now: Millis) -> Option<Act> {
        let columns = self.columns[usize::from(self.wall)].min(fitting);
        let mut act = None;
        ScrollArea::vertical().id_salt("thẻ").auto_shrink(false).show(ui, |ui| {
            // Chừa chỗ cho thanh cuộn, để nó không đè lên mép thẻ.
            let bar = ui.spacing().scroll.bar_width;
            let width = ((ui.available_width() - bar - gap * (columns - 1) as f32) / columns as f32).floor();
            let height = self.wall.then(|| ((ui.clip_rect().height() - gap) / 2.0 - 2.0).floor().max(230.0));
            ui.spacing_mut().item_spacing = Vec2::splat(gap);
            for row in state.targets.chunks(columns) {
                ui.horizontal_top(|ui| {
                    for target in row {
                        let mut picked = self.picked.get(&target.row.id).copied();
                        let card = Card { monitor, target, names: &state.names, now, detours: self.detours, since, height };
                        let done = ui.scope(|ui| {
                            ui.spacing_mut().item_spacing = vec2(8.0, 4.0);
                            card.show(ui, width, &mut picked)
                        });
                        act = done.inner.or(act.take());
                        match picked {
                            Some(subject) => _ = self.picked.insert(target.row.id, subject),
                            None => _ = self.picked.remove(&target.row.id),
                        }
                    }
                });
            }
        });
        act
    }
}

/// Bốn ô vuông.
pub fn tiles(painter: &Painter, square: Rect, palette: &Palette) {
    for corner in [square.left_top(), square.right_top(), square.left_bottom(), square.right_bottom()] {
        let inward = (square.center() - corner).normalized() * 3.0 * std::f32::consts::SQRT_2;
        painter.rect_filled(Rect::from_center_size(corner + inward, Vec2::splat(6.0)), 1.0, palette.latency);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn choices_are_remembered() {
        let mut page = Overview::open(None);
        (page.columns, page.wall, page.detours, page.since) = ([3, 4], true, Detours::Only, 77);
        let text = page.encode();
        assert_eq!(text, "3 4 1 2 77");
        assert_eq!(Overview::open(Some(&text)).encode(), text);
    }

    #[test]
    fn broken_memory_gives_the_default_page() {
        for text in ["", "rác", "0 4 0 0 0", "2 5 0 0 0", "2 4 0 3 0", "2 4 0 0 x", "2 4 0 0", "2 4 0 0 0 0"] {
            assert_eq!(Overview::open(Some(&text.to_owned())).encode(), "2 4 0 0 0", "{text:?}");
        }
    }
}
