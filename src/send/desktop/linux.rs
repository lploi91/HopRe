//! Nhờ môi trường desktop hiện thông báo, qua D-Bus.

use crate::trf;
use std::collections::HashMap;
use std::sync::{Mutex, PoisonError};
use std::time::Duration;
use zbus::blocking::Connection;
use zbus::blocking::connection::Builder;
use zbus::zvariant::Value;

/// Thông báo dài hơn chừng này thì GNOME cũng không hiện hết.
pub const LONGEST: usize = 500;

/// Hệ thống không trả lời trong chừng này thì coi như không hiện được.
const PATIENCE: Duration = Duration::from_secs(10);

/// Giữ kết nối suốt lúc chương trình chạy, vì GNOME gỡ thông báo của những chương trình đã ngắt kết nối.
#[derive(Default)]
pub struct Desktop(Mutex<Option<Connection>>);

impl Desktop {
    pub fn show(&self, title: &str, body: &str) -> Result<(), String> {
        let mut kept = self.0.lock().unwrap_or_else(PoisonError::into_inner);
        let shown = match kept.take() {
            Some(connection) => Ok(connection),
            None => Builder::session().and_then(|session| session.method_timeout(PATIENCE).build()),
        }
        .and_then(|connection| notify(&connection, title, body).map(|()| connection));
        match shown {
            Ok(connection) => {
                *kept = Some(connection);
                Ok(())
            }
            // Lần sau nối lại từ đầu, vì có thể phiên làm việc vừa khởi động lại.
            Err(error) => Err(trf!("hệ thống không hiện được thông báo ({error})", "the system cannot show notifications ({error})")),
        }
    }
}

fn notify(connection: &Connection, title: &str, body: &str) -> zbus::Result<()> {
    const PLACE: &str = "org.freedesktop.Notifications";
    let replaces = 0u32;
    // Trùng tên với tệp `.desktop`, để GNOME hiện đúng biểu tượng, và mở cửa sổ khi người dùng bấm vào thông báo.
    let hints = HashMap::from([("desktop-entry", Value::from("hopre"))]);
    let (actions, expires): (&[&str], i32) = (&[], -1);
    let question = (crate::NAME, replaces, "hopre", title, escape(body), actions, hints, expires);
    connection.call_method(Some(PLACE), "/org/freedesktop/Notifications", Some(PLACE), "Notify", &question).map(drop)
}

/// Nội dung thông báo được hiểu là có định dạng kiểu HTML.
fn escape(text: &str) -> String {
    text.replace('&', "&amp;").replace('<', "&lt;").replace('>', "&gt;")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn body_is_not_markup() {
        assert_eq!(escape("a & b <i>c</i>"), "a &amp; b &lt;i&gt;c&lt;/i&gt;");
    }
}
