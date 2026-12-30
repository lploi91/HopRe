//! Đưa tin ra ngoài chương trình: thông báo trên màn hình, Zalo, Telegram.

pub mod book;
pub mod bot;
pub mod desktop;
pub mod queue;
pub mod text;

use std::fmt;
use std::time::Duration;

/// Dịch vụ nhắn tin có bot.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Service {
    Zalo,
    Telegram,
}

impl Service {
    pub const ALL: [Self; 2] = [Self::Zalo, Self::Telegram];

    /// Dạng ghi trên đĩa.
    pub fn code(self) -> &'static str {
        match self {
            Self::Zalo => "zalo",
            Self::Telegram => "telegram",
        }
    }
}

impl fmt::Display for Service {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(match self {
            Self::Zalo => "Zalo",
            Self::Telegram => "Telegram",
        })
    }
}

/// Nơi nhận tin.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Channel {
    /// Thông báo trên màn hình máy này.
    Desktop,
    Bot(Service),
}

impl Channel {
    pub const ALL: [Self; 3] = [Self::Desktop, Self::Bot(Service::Zalo), Self::Bot(Service::Telegram)];

    /// Thứ tự trong [`Self::ALL`].
    pub fn index(self) -> usize {
        match self {
            Self::Desktop => 0,
            Self::Bot(service) => 1 + service as usize,
        }
    }
}

/// Mã điều khiển bot. Ai có mã này thì nhắn tin thay bot được, nên không bao giờ in ra.
#[derive(Clone, PartialEq, Eq)]
pub struct Token(String);

impl Token {
    /// Tìm mã trong đoạn người dùng dán vào, vì họ có thể chép cả tin nhắn chứa mã.
    pub fn find(text: &str) -> Option<Self> {
        let is_token = |word: &&str| {
            word.split_once(':').is_some_and(|(bot, secret)| {
                let is_plain = |letter: char| letter.is_ascii_alphanumeric() || "_-.=~+".contains(letter);
                !bot.is_empty() && bot.chars().all(|letter| letter.is_ascii_digit()) && secret.len() >= 10 && secret.chars().all(is_plain)
            })
        };
        let words = text.split_whitespace().map(|word| word.trim_matches(|letter| "\"'`.,;()<>“”".contains(letter)));
        words.filter(is_token).max_by_key(|word| word.len()).map(|word| Self(word.to_owned()))
    }
}

impl fmt::Debug for Token {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str("Token(…)")
    }
}

/// Người hoặc nhóm nhận tin của bot.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Contact {
    /// Mã cuộc trò chuyện, do dịch vụ đặt.
    pub chat: String,
    pub name: String,
}

/// Gửi tới đâu.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Address {
    Desktop,
    Chat { service: Service, token: Token, chat: String },
}

/// Vì sao không gửi được. Lời giải thích viết thường và không có dấu chấm cuối câu.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Failure {
    /// Lát nữa gửi lại thì có thể được. `after` là thời gian máy chủ bắt đợi.
    Later { reason: String, after: Option<Duration> },
    /// Gửi lại cũng vô ích, cho tới khi người dùng sửa.
    Stuck(String),
    /// Riêng tin này không được nhận.
    Refused(String),
}

impl Failure {
    pub fn reason(&self) -> &str {
        match self {
            Self::Later { reason, .. } | Self::Stuck(reason) | Self::Refused(reason) => reason,
        }
    }
}

/// Đường đưa tin ra ngoài, tách ra để kiểm thử không gửi đi đâu cả. Hàm nào cũng có thể mất nhiều giây.
pub trait Carrier: Send + Sync + 'static {
    /// Đưa các dòng tin tới nơi, thành một tin.
    fn deliver(&self, to: &Address, lines: &[String]) -> Result<(), Failure>;
    /// Tên của bot có mã này.
    fn bot_name(&self, service: Service, token: &Token) -> Result<String, Failure>;
    /// Đợi vài giây xem ai vừa nhắn cho bot. `next` là số của tin kế tiếp cần đọc.
    fn listen(&self, service: Service, token: &Token, next: &mut i64) -> Result<Vec<Contact>, Failure>;
}

#[derive(Default)]
pub struct LiveCarrier {
    bots: bot::Client,
    desktop: desktop::Desktop,
}

impl Carrier for LiveCarrier {
    fn deliver(&self, to: &Address, lines: &[String]) -> Result<(), Failure> {
        match to {
            Address::Desktop => {
                let (title, body) = text::headline(lines, desktop::LONGEST);
                self.desktop.show(&title, &body).map_err(|reason| Failure::Later { reason, after: None })
            }
            Address::Chat { service, token, chat } => self.bots.send(*service, token, chat, &text::fit(lines, bot::LONGEST)),
        }
    }
    fn bot_name(&self, service: Service, token: &Token) -> Result<String, Failure> {
        self.bots.bot_name(service, token)
    }
    fn listen(&self, service: Service, token: &Token, next: &mut i64) -> Result<Vec<Contact>, Failure> {
        self.bots.listen(service, token, next)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn token_is_found_in_a_pasted_message() {
        let secret = "AAHdqTcvCH1vGWJxfSeofSAs0K5PALDsaw";
        let found = |text: &str| Token::find(text).map(|token| token.0);
        let token = Some(format!("4839574812:{secret}"));
        assert_eq!(found(&format!("4839574812:{secret}")), token);
        assert_eq!(found(&format!("  \n4839574812:{secret}\n")), token);
        assert_eq!(found(&format!("Use this token to access the HTTP API:\n4839574812:{secret}\nKeep your token secure")), token);
        assert_eq!(found(&format!("Bot Token: \"4839574812:{secret}\".")), token);
        assert_eq!(found("lúc 14:02:10 ngày 26/12, 12345:67890"), None);
        assert_eq!(found(&format!("4839574812:{secret}/../../x?y")), None, "không để lẫn ký tự làm hỏng địa chỉ");
        assert_eq!(found(&format!(":{secret} token:{secret}")), None);
        assert_eq!(found(""), None);
        assert_eq!(format!("{:?}", Token::find(&format!("4839574812:{secret}"))), "Some(Token(…))");
    }

    #[test]
    fn channels_know_their_place() {
        assert_eq!(Channel::ALL.map(Channel::index), [0, 1, 2]);
    }
}
