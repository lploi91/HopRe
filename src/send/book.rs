//! Các nơi nhận tin mà người dùng đã đặt, trong một tệp riêng chỉ chủ máy đọc được: ai có mã của bot thì nhắn tin thay
//! bot được, nên mã không nằm chung với lịch sử đo.

use super::{Address, Channel, Contact, Service, Token};
use crate::trf;
use serde_json::{Value, json};
use std::fs::{self, File};
use std::io::{self, Write};
use std::path::Path;

/// Tên tệp, nằm cạnh lịch sử đo.
pub const FILE: &str = "noi-nhan.json";

/// Một bot đã nối và người nhận tin của nó.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Account {
    pub on: bool,
    pub token: Token,
    /// Tên bot.
    pub bot: String,
    pub contact: Contact,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Book {
    pub desktop: bool,
    /// Theo thứ tự của [`Service`].
    accounts: [Option<Account>; 2],
}

impl Default for Book {
    fn default() -> Self {
        Self { desktop: true, accounts: [None, None] }
    }
}

impl Book {
    /// Chưa có tệp thì là mặc định.
    pub fn load(path: &Path) -> Result<Self, String> {
        let broken = |why: String| trf!("Không đọc được {}: {why}", "Cannot read {}: {why}", path.display());
        let text = match fs::read_to_string(path) {
            Ok(text) => text,
            Err(error) if error.kind() == io::ErrorKind::NotFound => return Ok(Self::default()),
            Err(error) => return Err(broken(error.to_string())),
        };
        let saved: Value = serde_json::from_str(&text).map_err(|error| broken(error.to_string()))?;
        let desktop = saved["desktop"].as_bool().unwrap_or(true);
        Ok(Self { desktop, accounts: Service::ALL.map(|service| read_account(&saved[service.code()])) })
    }

    pub fn save(&self, path: &Path) -> io::Result<()> {
        let mut saved = json!({ "desktop": self.desktop });
        for service in Service::ALL {
            if let Some(Account { on, token, bot, contact }) = self.account(service) {
                saved[service.code()] = json!({ "on": on, "token": token.0, "bot": bot, "chat": contact.chat, "name": contact.name });
            }
        }
        // Ghi ra tệp khác rồi mới đổi tên, để mất điện giữa chừng thì vẫn còn tệp cũ.
        let fresh = path.with_extension("moi");
        let _ = fs::remove_file(&fresh);
        let mut options = File::options();
        #[cfg(unix)]
        std::os::unix::fs::OpenOptionsExt::mode(&mut options, 0o600);
        let mut file = options.write(true).create_new(true).open(&fresh)?;
        file.write_all(format!("{saved:#}\n").as_bytes())?;
        file.sync_all()?;
        fs::rename(&fresh, path)
    }

    pub fn account(&self, service: Service) -> Option<&Account> {
        self.accounts[service as usize].as_ref()
    }

    pub fn set_account(&mut self, service: Service, account: Option<Account>) {
        self.accounts[service as usize] = account;
    }

    /// Nơi nhận này đang bật, nghĩa là muốn được gửi tin.
    pub fn is_on(&self, channel: Channel) -> bool {
        match channel {
            Channel::Desktop => self.desktop,
            Channel::Bot(service) => self.account(service).is_some_and(|account| account.on),
        }
    }

    pub fn set_on(&mut self, channel: Channel, on: bool) {
        match channel {
            Channel::Desktop => self.desktop = on,
            Channel::Bot(service) => self.accounts[service as usize].iter_mut().for_each(|account| account.on = on),
        }
    }

    /// Gửi tới đâu, dù đang bật hay tắt. `None` là chưa nối bot.
    pub fn address(&self, channel: Channel) -> Option<Address> {
        match channel {
            Channel::Desktop => Some(Address::Desktop),
            Channel::Bot(service) => self.account(service).map(|Account { token, contact, .. }| {
                let (token, chat) = (token.clone(), contact.chat.clone());
                Address::Chat { service, token, chat }
            }),
        }
    }
}

/// Thiếu mã hoặc thiếu người nhận thì coi như chưa nối.
fn read_account(saved: &Value) -> Option<Account> {
    let text = |name: &str| saved[name].as_str().map(str::to_owned);
    let contact = Contact { chat: text("chat")?, name: text("name").unwrap_or_default() };
    let token = Token::find(saved["token"].as_str()?)?;
    Some(Account { on: saved["on"].as_bool().unwrap_or(true), token, bot: text("bot").unwrap_or_default(), contact })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn account(on: bool) -> Account {
        let contact = Contact { chat: "6ede9afa".into(), name: "Lan “Mạng”".into() };
        Account { on, token: Token::find("4839574812:AAHdqTcvCH1vGWJxfSe").unwrap(), bot: "bot.abc".into(), contact }
    }

    #[test]
    fn book_survives_restart() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join(FILE);
        assert_eq!(Book::load(&path), Ok(Book::default()));
        let mut book = Book::default();
        assert!(book.is_on(Channel::Desktop) && !book.is_on(Channel::Bot(Service::Zalo)));
        book.set_on(Channel::Desktop, false);
        book.set_on(Channel::Bot(Service::Zalo), true);
        assert_eq!(
            (book.is_on(Channel::Bot(Service::Zalo)), book.address(Channel::Bot(Service::Zalo))),
            (false, None),
            "chưa nối thì không bật được"
        );
        book.set_account(Service::Zalo, Some(account(true)));
        book.set_account(Service::Telegram, Some(account(true)));
        book.set_on(Channel::Bot(Service::Telegram), false);
        for _ in 0..2 {
            book.save(&path).unwrap();
            assert_eq!(Book::load(&path).as_ref(), Ok(&book));
        }
        assert_eq!(Channel::ALL.map(|channel| book.is_on(channel)), [false, true, false]);
        let there = Address::Chat { service: Service::Telegram, token: account(true).token, chat: "6ede9afa".into() };
        assert_eq!((book.address(Channel::Bot(Service::Telegram)), book.address(Channel::Desktop)), (Some(there), Some(Address::Desktop)));
        book.set_account(Service::Zalo, None);
        book.save(&path).unwrap();
        assert_eq!(Book::load(&path).unwrap().account(Service::Zalo), None);
        assert_eq!(fs::read_dir(dir.path()).unwrap().count(), 1, "không để lại tệp tạm");
    }

    #[cfg(unix)]
    #[test]
    fn token_file_is_private() {
        use std::os::unix::fs::PermissionsExt;
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join(FILE);
        // Tệp cũ, hoặc tệp tạm của lần ghi dở, có thể đang để ai cũng đọc được.
        for old in [path.clone(), path.with_extension("moi")] {
            fs::write(&old, "{}").unwrap();
            fs::set_permissions(&old, fs::Permissions::from_mode(0o644)).unwrap();
        }
        Book::default().save(&path).unwrap();
        assert_eq!(fs::metadata(&path).unwrap().permissions().mode() & 0o777, 0o600);
    }

    #[test]
    fn damaged_file_is_reported() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join(FILE);
        let load = |text: &str| {
            fs::write(&path, text).unwrap();
            Book::load(&path)
        };
        assert!(load("{\"desktop\": tr").unwrap_err().contains(FILE));
        assert!(Book::load(dir.path()).is_err(), "có đó mà không đọc được thì không phải là chưa đặt gì");
        assert_eq!(load("{}"), Ok(Book::default()));
        assert_eq!(load("[1]"), Ok(Book::default()));
        let partly = load(
            "{\"desktop\": false, \"zalo\": {\"token\": \"sai\", \"chat\": \"1\"}, \"telegram\": {\"token\": \"4839574812:AAHdqTcvCH1vGWJxfSe\"}}",
        );
        assert_eq!(partly, Ok(Book { desktop: false, accounts: [None, None] }), "thiếu người nhận hay sai mã thì phải nối lại");
    }
}
