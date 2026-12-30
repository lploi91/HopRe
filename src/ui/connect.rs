//! Hộp thoại nối bot: tạo bot, dán mã, rồi chọn người nhận trong số những người đã nhắn cho bot.

use super::targets;
use super::theme::{bold, outlined};
use crate::format::capitalized;
use crate::health::handle;
use crate::monitor::{Monitor, Pairing, Step};
use crate::send::Service;
use crate::{tr, trf};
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
            ui.label(RichText::new(trf!("Nối {}", "Connect {}", self.service)).font(bold(18.0)));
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
                let next = |ui: &mut Ui| ui.add_enabled(!self.text.trim().is_empty(), Button::new(tr!("Tiếp", "Next"))).clicked();
                if step == Step::Token && (next(ui) || is_entered) {
                    monitor.pair(self.service, &self.text);
                }
                is_closed = ui.button(if step == Step::Done { tr!("Xong", "Done") } else { tr!("Thôi", "Cancel") }).clicked();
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
                ui.label(tr!(
                    "1. Trong Zalo, tìm “Zalo Bot Manager” rồi chọn “Tạo bot”. Tên bot phải bắt đầu bằng chữ “Bot”.",
                    "1. In Zalo, search for “Zalo Bot Manager” and choose “Tạo bot” (Create bot). The bot name must start with “Bot”."
                ));
                ui.label(tr!(
                    "2. Zalo gửi mã của bot vào tin nhắn. Chép mã đó, hoặc cả tin nhắn, rồi dán vào đây:",
                    "2. Zalo sends you the bot token in a message. Copy the token, or the whole message, and paste it here:"
                ));
            }
            Service::Telegram => {
                ui.label(tr!(
                    "1. Trong Telegram, tìm “@BotFather”, nhắn “/newbot” rồi đặt tên theo lời hướng dẫn.",
                    "1. In Telegram, search for “@BotFather”, send “/newbot” and choose a name as instructed."
                ));
                ui.label(tr!(
                    "2. BotFather trả lời kèm mã của bot. Chép mã đó, hoặc cả tin nhắn, rồi dán vào đây:",
                    "2. BotFather replies with the bot token. Copy the token, or the whole message, and paste it here:"
                ));
            }
        }
        let field = ui.add_enabled_ui(!is_checking, |ui| {
            let field =
                TextEdit::singleline(&mut self.text).password(true).hint_text(tr!("Mã của bot", "Bot token")).desired_width(f32::INFINITY);
            let field = outlined(ui, |ui| ui.add(field));
            field.widget_info(|| WidgetInfo::labeled(Role::TextInput, !is_checking, tr!("Mã của bot", "Bot token")));
            if std::mem::take(&mut self.is_new) {
                field.request_focus();
            }
            field
        });
        ui.label(
            RichText::new(trf!(
                "Mã được cất ở tệp riêng trên máy này, và chỉ được gửi cho {service}.",
                "The token is kept in a separate file on this computer and is only sent to {service}."
            ))
            .small()
            .weak(),
        );
        if let Some(problem) = problem {
            targets::problem(ui, &format!("{}.", capitalized(problem)));
        }
        if service == Service::Telegram {
            let note = tr!(
                "Nhiều nhà mạng ở Việt Nam chặn Telegram. Máy này không vào được Telegram thì cũng không gửi được cảnh báo.",
                "Many providers in Vietnam block Telegram. If this computer cannot reach Telegram, it cannot send alerts either."
            );
            ui.label(RichText::new(note).small().weak());
        }
        if is_checking {
            waiting(ui, &trf!("Đang hỏi {service} về bot này…", "Asking {service} about this bot…"));
        }
        field.inner.lost_focus() && ui.input(|input| input.key_pressed(Key::Enter))
    }

    /// Hai bước sau: nhắn cho bot, rồi chọn người nhận.
    fn choose(&self, ui: &mut Ui, monitor: &Monitor, pairing: &Pairing) {
        let (service, bot) = (self.service, handle(self.service, &pairing.bot));
        if pairing.step == Step::Done {
            ui.label(trf!(
                "Đã nối. Mở {service} để xem lời chào mà {bot} vừa gửi.",
                "Connected. Open {service} to see the greeting that {bot} has just sent."
            ));
            return;
        }
        ui.label(trf!("Đã tìm thấy {bot}.", "Found {bot}."));
        match service {
            Service::Zalo => {
                _ = ui.label(tr!(
                    "3. Mở Zalo bằng tài khoản sẽ nhận cảnh báo, vào cuộc trò chuyện với bot rồi nhắn một câu bất kỳ.",
                    "3. Open Zalo with the account that will receive the alerts, go to the chat with the bot and send any message."
                ))
            }
            Service::Telegram => {
                ui.label(tr!(
                    "3. Mở Telegram bằng tài khoản sẽ nhận cảnh báo, vào cuộc trò chuyện với bot rồi bấm “Start”.",
                    "3. Open Telegram with the account that will receive the alerts, go to the chat with the bot and press “Start”."
                ));
                ui.hyperlink_to(trf!("Mở cuộc trò chuyện với {bot}", "Open the chat with {bot}"), format!("https://t.me/{}", pairing.bot));
                ui.label(
                    RichText::new(tr!(
                        "Muốn cả nhóm cùng nhận thì thêm bot vào nhóm.",
                        "To alert a whole group, add the bot to the group."
                    ))
                    .small()
                    .weak(),
                );
            }
        }
        ui.label(tr!("4. Chọn người nhận trong số những người đã nhắn:", "4. Choose the recipient from those who have sent a message:"));
        let is_greeting = pairing.step == Step::Greeting;
        let names = ScrollArea::vertical().id_salt("người nhận").max_height(150.0);
        names.show(ui, |ui| {
            for contact in &pairing.heard {
                let choice = Button::new(trf!("Gửi cho {}", "Send to {}", contact.name)).min_size(vec2(ui.available_width(), 30.0));
                if ui.add_enabled(!is_greeting, choice).clicked() {
                    monitor.accept(contact.clone());
                }
            }
        });
        if is_greeting {
            waiting(ui, tr!("Đang gửi lời chào…", "Sending the greeting…"));
        } else {
            waiting(
                ui,
                if pairing.heard.is_empty() {
                    tr!("Đang đợi tin nhắn…", "Waiting for a message…")
                } else {
                    tr!("Đang đợi thêm…", "Waiting for more…")
                },
            );
        }
        if let Some(reason) = &pairing.unsent {
            targets::problem(
                ui,
                &trf!(
                    "Chưa gửi được lời chào: {reason}. Bấm lại để thử lần nữa.",
                    "The greeting was not sent: {reason}. Click again to retry."
                ),
            );
        }
        if let Some(reason) = &pairing.problem {
            targets::problem(ui, &trf!("Chưa nghe được tin nhắn: {reason}. Đang thử lại.", "Cannot receive messages: {reason}. Retrying."));
        }
    }
}

fn waiting(ui: &mut Ui, what: &str) {
    ui.horizontal(|ui| {
        ui.add(Spinner::new().size(14.0));
        ui.label(RichText::new(what).weak());
    });
}
