//! Phần "Báo tới" của trang cảnh báo: màn hình này, Zalo, Telegram.

use super::connect::{Connect, handle};
use super::targets;
use super::theme::{BODY, bold, outlined};
use crate::format;
use crate::model::Millis;
use crate::monitor::{Delivery, Monitor, Outlet, State};
use crate::send::{Channel, Service};
use egui::{Align, Id, Label, Layout, Modal, Response, RichText, Role, Sense, Ui, UiBuilder, WidgetInfo, vec2};

#[derive(Default)]
pub struct Outlets {
    /// Vừa bấm bật hay tắt mà luồng gom chưa làm xong. Hiện luôn ý người dùng, để ô không nháy về giá trị cũ.
    wanted: [Option<bool>; 3],
    dialog: Option<Dialog>,
}

enum Dialog {
    Connect(Connect),
    /// Hỏi lại trước khi ngắt bot.
    Unlink(Service),
}

impl Outlets {
    pub fn show(&mut self, ui: &mut Ui, monitor: &Monitor, state: &State, now: Millis) {
        ui.horizontal(|ui| {
            ui.label(RichText::new("Báo tới").font(bold(BODY)));
            let note = "Chỉ gửi được trong lúc chương trình đang mở, thu nhỏ cũng được";
            ui.add(Label::new(RichText::new(note).small().weak()).truncate());
        });
        if let Some(error) = &state.book_error {
            targets::problem(ui, error);
        }
        for channel in Channel::ALL {
            self.row(ui, monitor, channel, state.outlet(channel), now);
        }
        let is_open = match &mut self.dialog {
            Some(Dialog::Connect(connect)) => connect.show(ui, monitor, state.pairing.as_ref()),
            Some(Dialog::Unlink(service)) => confirm_unlink(ui, monitor, *service, state.outlet(Channel::Bot(*service))),
            None => return,
        };
        if !is_open {
            self.dialog = None;
        }
    }

    fn row(&mut self, ui: &mut Ui, monitor: &Monitor, channel: Channel, outlet: &Outlet, now: Millis) {
        const NAME: f32 = 124.0;
        ui.horizontal(|ui| {
            let (place, _) = ui.allocate_exact_size(vec2(NAME, ui.spacing().interact_size.y), Sense::hover());
            let builder = UiBuilder::new().id_salt(("nơi nhận", channel.index())).max_rect(place);
            let mut cell = ui.new_child(builder.layout(Layout::left_to_right(Align::Center)));
            let is_linked = channel == Channel::Desktop || outlet.link.is_some();
            if is_linked {
                self.switch(&mut cell, monitor, channel, outlet.is_on);
            } else {
                // Chưa nối thì chưa có gì để bật, nhưng tên vẫn thẳng cột với các hàng khác.
                cell.add_space(cell.spacing().icon_width + cell.spacing().icon_spacing);
                cell.label(RichText::new(name(channel)).weak());
            }
            ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                self.buttons(ui, monitor, channel, outlet);
                let (is_problem, words) = standing(channel, outlet, now);
                ui.with_layout(Layout::left_to_right(Align::Center), |ui| {
                    if is_problem {
                        targets::problem(ui, &words);
                    } else {
                        ui.add(Label::new(RichText::new(words).weak()).wrap());
                    }
                });
            });
        });
    }

    fn switch(&mut self, ui: &mut Ui, monitor: &Monitor, channel: Channel, is_on: bool) {
        let wanted = &mut self.wanted[channel.index()];
        wanted.take_if(|wanted| *wanted == is_on);
        let mut on = wanted.unwrap_or(is_on);
        let response = outlined(ui, |ui| ui.checkbox(&mut on, name(channel)));
        let label = match channel {
            Channel::Desktop => "Hiện thông báo trên màn hình này".to_owned(),
            Channel::Bot(service) => format!("Gửi cảnh báo qua {service}"),
        };
        response.widget_info(|| WidgetInfo::selected(Role::CheckBox, true, on, label.as_str()));
        if response.on_hover_text(label.as_str()).changed() {
            *wanted = Some(on);
            monitor.set_channel(channel, on);
        }
    }

    /// Các nút ở cuối hàng, kể từ bên phải.
    fn buttons(&mut self, ui: &mut Ui, monitor: &Monitor, channel: Channel, outlet: &Outlet) {
        let button = |ui: &mut Ui, text: &str, label: String| -> Response {
            let response = ui.button(text);
            response.widget_info(|| WidgetInfo::labeled(Role::Button, true, label.as_str()));
            response
        };
        if let Channel::Bot(service) = channel {
            if outlet.link.is_none() {
                if button(ui, "Nối bot", format!("Nối {service}")).clicked() {
                    self.dialog = Some(Dialog::Connect(Connect::open(service)));
                }
                return;
            }
            if button(ui, "Ngắt", format!("Ngắt {service}")).clicked() {
                self.dialog = Some(Dialog::Unlink(service));
            }
            let is_broken = matches!(outlet.latest, Some(Delivery::Failed { is_final: true, .. }));
            if is_broken && button(ui, "Nối lại", format!("Nối lại {service}")).clicked() {
                self.dialog = Some(Dialog::Connect(Connect::open(service)));
            }
        }
        let label = match channel {
            Channel::Desktop => "Hiện thử một thông báo".to_owned(),
            Channel::Bot(service) => format!("Gửi thử qua {service}"),
        };
        if button(ui, "Gửi thử", label).clicked() {
            monitor.try_channel(channel);
        }
    }
}

fn name(channel: Channel) -> String {
    match channel {
        Channel::Desktop => "Màn hình này".into(),
        Channel::Bot(service) => service.to_string(),
    }
}

/// Nơi nhận này đang thế nào, và đó có phải là trục trặc không.
fn standing(channel: Channel, outlet: &Outlet, now: Millis) -> (bool, String) {
    let Outlet { is_on, link, waiting, latest } = outlet;
    let whom = match (channel, link) {
        (Channel::Bot(service), Some(link)) => format!("Gửi cho {} qua {}", link.name, handle(service, &link.bot)),
        (Channel::Bot(_), None) => return (false, "Chưa nối".into()),
        (Channel::Desktop, _) => "Hiện ở góc màn hình".into(),
    };
    match latest {
        Some(Delivery::Trying) => (false, "Đang gửi thử…".into()),
        Some(Delivery::Failed { reason, is_final }) => {
            let rest = match (waiting, is_final) {
                (0, _) => String::new(),
                (_, false) => format!(" {waiting} việc đang đợi, sẽ tự gửi lại."),
                (_, true) => format!(" {waiting} việc đang đợi."),
            };
            (true, format!("Chưa gửi được: {reason}.{rest}"))
        }
        _ if !is_on => (false, format!("{whom}, đang tắt")),
        Some(Delivery::Arrived(at)) => (false, format!("{whom}, tin gần nhất lúc {}", format::moment(*at, now))),
        None => (false, whom),
    }
}

/// Trả về `false` khi hỏi xong.
fn confirm_unlink(ui: &Ui, monitor: &Monitor, service: Service, outlet: &Outlet) -> bool {
    let mut is_open = outlet.link.is_some();
    let modal = Modal::new(Id::unique("ngắt bot")).show(ui.ctx(), |ui| {
        ui.set_width(360.0);
        ui.label(RichText::new(format!("Ngắt {service}?")).font(bold(16.0)));
        let who = outlet.link.as_ref().map_or("Người nhận", |link| &link.name);
        ui.label(format!("{who} sẽ không nhận được cảnh báo nữa, và chương trình quên mã của bot. Muốn dùng lại thì phải nối từ đầu."));
        ui.add_space(8.0);
        ui.horizontal(|ui| {
            if ui.button("Giữ lại").clicked() {
                is_open = false;
            }
            if ui.button("Ngắt hẳn").clicked() {
                monitor.unlink(service);
                is_open = false;
            }
        });
    });
    is_open && !modal.should_close()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::monitor::Link;

    #[test]
    fn standing_is_told() {
        let told = |channel, is_on, waiting, latest| {
            let link = (channel != Channel::Desktop).then(|| Link { bot: "baomang_bot".into(), name: "Lan Trần".into() });
            standing(channel, &Outlet { is_on, link, waiting, latest }, 0)
        };
        let telegram = Channel::Bot(Service::Telegram);
        assert_eq!(told(Channel::Desktop, true, 0, None), (false, "Hiện ở góc màn hình".into()));
        assert_eq!(told(telegram, true, 0, None), (false, "Gửi cho Lan Trần qua @baomang_bot".into()));
        assert_eq!(told(telegram, false, 0, None), (false, "Gửi cho Lan Trần qua @baomang_bot, đang tắt".into()));
        let arrived = told(Channel::Bot(Service::Zalo), true, 0, Some(Delivery::Arrived(0))).1;
        assert_eq!(arrived, format!("Gửi cho Lan Trần qua baomang_bot, tin gần nhất lúc {}", format::moment(0, 0)));
        let failed = |is_final| Some(Delivery::Failed { reason: "không có mạng".into(), is_final });
        assert_eq!(told(telegram, true, 3, failed(false)), (true, "Chưa gửi được: không có mạng. 3 việc đang đợi, sẽ tự gửi lại.".into()));
        assert_eq!(told(telegram, true, 3, failed(true)), (true, "Chưa gửi được: không có mạng. 3 việc đang đợi.".into()));
        assert_eq!(told(telegram, true, 0, failed(true)), (true, "Chưa gửi được: không có mạng.".into()));
        assert_eq!(told(telegram, true, 0, Some(Delivery::Trying)), (false, "Đang gửi thử…".into()));
        assert_eq!(standing(telegram, &Outlet::default(), 0), (false, "Chưa nối".into()));
    }
}
