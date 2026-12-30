//! Phần "Báo tới" của trang cảnh báo: màn hình này, Zalo, Telegram.

use super::connect::Connect;
use super::targets;
use super::theme::{BODY, bold, outlined};
use crate::health::outlet_standing as standing;
use crate::model::Millis;
use crate::monitor::{Delivery, Monitor, Outlet, State};
use crate::send::{Channel, Service};
use crate::{tr, trf};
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
            ui.label(RichText::new(tr!("Báo tới", "Alert through")).font(bold(BODY)));
            let note = tr!(
                "Chỉ gửi được trong lúc chương trình đang mở, thu nhỏ cũng được",
                "Alerts are only sent while the program is open; minimized is fine"
            );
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
            Channel::Desktop => tr!("Hiện thông báo trên màn hình này", "Show notifications on this screen").to_owned(),
            Channel::Bot(service) => trf!("Gửi cảnh báo qua {service}", "Send alerts through {service}"),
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
                if button(ui, tr!("Nối bot", "Connect bot"), trf!("Nối {service}", "Connect {service}")).clicked() {
                    self.dialog = Some(Dialog::Connect(Connect::open(service)));
                }
                return;
            }
            if button(ui, tr!("Ngắt", "Disconnect"), trf!("Ngắt {service}", "Disconnect {service}")).clicked() {
                self.dialog = Some(Dialog::Unlink(service));
            }
            let is_broken = matches!(outlet.latest, Some(Delivery::Failed { is_final: true, .. }));
            if is_broken && button(ui, tr!("Nối lại", "Reconnect"), trf!("Nối lại {service}", "Reconnect {service}")).clicked() {
                self.dialog = Some(Dialog::Connect(Connect::open(service)));
            }
        }
        let label = match channel {
            Channel::Desktop => tr!("Hiện thử một thông báo", "Show a test notification").to_owned(),
            Channel::Bot(service) => trf!("Gửi thử qua {service}", "Send a test through {service}"),
        };
        if button(ui, tr!("Gửi thử", "Send test"), label).clicked() {
            monitor.try_channel(channel);
        }
    }
}

fn name(channel: Channel) -> String {
    match channel {
        Channel::Desktop => tr!("Màn hình này", "This screen").into(),
        Channel::Bot(service) => service.to_string(),
    }
}

/// Trả về `false` khi hỏi xong.
fn confirm_unlink(ui: &Ui, monitor: &Monitor, service: Service, outlet: &Outlet) -> bool {
    let mut is_open = outlet.link.is_some();
    let modal = Modal::new(Id::unique("ngắt bot")).show(ui.ctx(), |ui| {
        ui.set_width(360.0);
        ui.label(RichText::new(trf!("Ngắt {service}?", "Disconnect {service}?")).font(bold(16.0)));
        let who = outlet.link.as_ref().map_or(tr!("Người nhận", "The recipient"), |link| &link.name);
        ui.label(trf!("{who} sẽ không nhận được cảnh báo nữa, và chương trình quên mã của bot. Muốn dùng lại thì phải nối từ đầu.", "{who} will no longer receive alerts, and the program will forget the bot token. To use it again you will have to connect from the start."));
        ui.add_space(8.0);
        ui.horizontal(|ui| {
            if ui.button(tr!("Giữ lại", "Keep")).clicked() {
                is_open = false;
            }
            if ui.button(tr!("Ngắt hẳn", "Disconnect")).clicked() {
                monitor.unlink(service);
                is_open = false;
            }
        });
    });
    is_open && !modal.should_close()
}
