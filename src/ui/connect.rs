//! Hộp thoại nối bot: tạo bot, dán mã, rồi chọn người nhận trong số những người đã nhắn cho bot.

use super::targets;
use super::theme::{bold, outlined};
use crate::format::capitalized;
use crate::monitor::{Monitor, Pairing, Step};
use crate::send::Service;
use egui::{Button, Id, Key, Modal, Modifiers, RichText, Role, ScrollArea, Spinner, TextEdit, Ui, WidgetInfo, vec2};

pub struct Connect {
    service: Service,
    /// Đoạn người dùng vừa dán, có mã của bot trong đó.
    text: String,
    is_new: bool,
}

impl Connect {
    pub fn open(service: Service) -> Self {
        Self { service, text: String::new(), is_new: true }
    }

    /// Trả về `false` khi người dùng đóng hộp thoại.
    pub fn show(&mut self, ui: &Ui, monitor: &Monitor, pairing: Option<&Pairing>) -> bool {
        let step = pairing.map_or(Step::Token, |pairing| pairing.step);
        let mut is_closed = false;
        let modal = Modal::new(Id::unique("nối bot")).show(ui.ctx(), |ui| {
            ui.set_width(450.0);
            ui.label(RichText::new(format!("Nối {}", self.service)).font(bold(18.0)));
            ui.add_space(4.0);
            let is_checking = step == Step::Checking;
            let is_entered = match pairing.filter(|_| !matches!(step, Step::Token | Step::Checking)) {
                Some(pairing) => {
                    self.choose(ui, monitor, pairing);
                    false
                }
                None => self.enter(ui, is_checking, pairing.and_then(|pairing| pairing.problem.as_deref())),
            };
            ui.add_space(4.0);
            ui.horizontal(|ui| {
                let next = |ui: &mut Ui| ui.add_enabled(!self.text.trim().is_empty(), Button::new("Tiếp")).clicked();
                if step == Step::Token && (next(ui) || is_entered) {
                    monitor.pair(self.service, &self.text);
                }
                is_closed = ui.button(if step == Step::Done { "Xong" } else { "Thôi" }).clicked();
            });
        });
        // Bấm ra ngoài thì vẫn mở, vì người dùng phải sang ứng dụng khác chép mã rồi bấm vào cửa sổ này để quay lại.
        let is_escaped = || ui.input_mut(|input| input.consume_key(Modifiers::NONE, Key::Escape));
        let is_open = !(is_closed || modal.is_top_modal && is_escaped());
        if !is_open {
            monitor.stop_pairing();
        }
        is_open
    }

    /// Hai bước đầu: tạo bot và dán mã của nó. Trả về `true` khi vừa bấm Enter trong ô mã.
    fn enter(&mut self, ui: &mut Ui, is_checking: bool, problem: Option<&str>) -> bool {
        let service = self.service;
        match service {
            Service::Zalo => {
                ui.label("1. Trong Zalo, tìm “Zalo Bot Manager” rồi chọn “Tạo bot”. Tên bot phải bắt đầu bằng chữ “Bot”.");
                ui.label("2. Zalo gửi mã của bot vào tin nhắn. Chép mã đó, hoặc cả tin nhắn, rồi dán vào đây:");
            }
            Service::Telegram => {
                ui.label("1. Trong Telegram, tìm “@BotFather”, nhắn “/newbot” rồi đặt tên theo lời hướng dẫn.");
                ui.label("2. BotFather trả lời kèm mã của bot. Chép mã đó, hoặc cả tin nhắn, rồi dán vào đây:");
            }
        }
        let field = ui.add_enabled_ui(!is_checking, |ui| {
            let field = TextEdit::singleline(&mut self.text).password(true).hint_text("Mã của bot").desired_width(f32::INFINITY);
            let field = outlined(ui, |ui| ui.add(field));
            field.widget_info(|| WidgetInfo::labeled(Role::TextInput, !is_checking, "Mã của bot"));
            if std::mem::take(&mut self.is_new) {
                field.request_focus();
            }
            field
        });
        ui.label(RichText::new(format!("Mã được cất ở tệp riêng trên máy này, và chỉ được gửi cho {service}.")).small().weak());
        if let Some(problem) = problem {
            targets::problem(ui, &format!("{}.", capitalized(problem)));
        }
        if service == Service::Telegram {
            let note = "Nhiều nhà mạng ở Việt Nam chặn Telegram. Máy này không vào được Telegram thì cũng không gửi được cảnh báo.";
            ui.label(RichText::new(note).small().weak());
        }
        if is_checking {
            waiting(ui, &format!("Đang hỏi {service} về bot này…"));
        }
        field.inner.lost_focus() && ui.input(|input| input.key_pressed(Key::Enter))
    }

    /// Hai bước sau: nhắn cho bot, rồi chọn người nhận.
    fn choose(&self, ui: &mut Ui, monitor: &Monitor, pairing: &Pairing) {
        let (service, bot) = (self.service, handle(self.service, &pairing.bot));
        if pairing.step == Step::Done {
            ui.label(format!("Đã nối. Mở {service} để xem lời chào mà {bot} vừa gửi."));
            return;
        }
        ui.label(format!("Đã tìm thấy {bot}."));
        match service {
            Service::Zalo => {
                _ = ui.label("3. Mở Zalo bằng tài khoản sẽ nhận cảnh báo, vào cuộc trò chuyện với bot rồi nhắn một câu bất kỳ.")
            }
            Service::Telegram => {
                ui.label("3. Mở Telegram bằng tài khoản sẽ nhận cảnh báo, vào cuộc trò chuyện với bot rồi bấm “Start”.");
                ui.hyperlink_to(format!("Mở cuộc trò chuyện với {bot}"), format!("https://t.me/{}", pairing.bot));
                ui.label(RichText::new("Muốn cả nhóm cùng nhận thì thêm bot vào nhóm.").small().weak());
            }
        }
        ui.label("4. Chọn người nhận trong số những người đã nhắn:");
        let is_greeting = pairing.step == Step::Greeting;
        let names = ScrollArea::vertical().id_salt("người nhận").max_height(150.0);
        names.show(ui, |ui| {
            for contact in &pairing.heard {
                let choice = Button::new(format!("Gửi cho {}", contact.name)).min_size(vec2(ui.available_width(), 30.0));
                if ui.add_enabled(!is_greeting, choice).clicked() {
                    monitor.accept(contact.clone());
                }
            }
        });
        if is_greeting {
            waiting(ui, "Đang gửi lời chào…");
        } else {
            waiting(ui, if pairing.heard.is_empty() { "Đang đợi tin nhắn…" } else { "Đang đợi thêm…" });
        }
        if let Some(reason) = &pairing.unsent {
            targets::problem(ui, &format!("Chưa gửi được lời chào: {reason}. Bấm lại để thử lần nữa."));
        }
        if let Some(reason) = &pairing.problem {
            targets::problem(ui, &format!("Chưa nghe được tin nhắn: {reason}. Đang thử lại."));
        }
    }
}

fn waiting(ui: &mut Ui, what: &str) {
    ui.horizontal(|ui| {
        ui.add(Spinner::new().size(14.0));
        ui.label(RichText::new(what).weak());
    });
}

/// Tên bot như người dùng thấy ở dịch vụ đó.
pub fn handle(service: Service, bot: &str) -> String {
    match service {
        Service::Zalo => bot.to_owned(),
        Service::Telegram => format!("@{bot}"),
    }
}
