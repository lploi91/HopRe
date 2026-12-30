//! Thông báo trên màn hình máy này. Mỗi hệ điều hành có một cách làm.

#[cfg(all(feature = "gui", target_os = "linux"))]
mod linux;
#[cfg(all(feature = "gui", target_os = "linux"))]
pub use linux::{Desktop, LONGEST};

#[cfg(windows)]
mod windows;
#[cfg(windows)]
pub use windows::{Desktop, LONGEST};

/// Bản dòng lệnh không có màn hình để hiện thông báo.
#[cfg(not(any(feature = "gui", windows)))]
mod none {
    use crate::tr;

    pub const LONGEST: usize = 500;

    #[derive(Default)]
    pub struct Desktop;

    impl Desktop {
        pub fn show(&self, _title: &str, _body: &str) -> Result<(), String> {
            Err(tr!(
                "bản dòng lệnh không hiện được thông báo trên màn hình",
                "the command-line version cannot show notifications on the screen"
            )
            .into())
        }
    }
}
#[cfg(not(any(feature = "gui", windows)))]
pub use none::{Desktop, LONGEST};

#[cfg(all(test, any(feature = "gui", windows)))]
mod tests {
    use super::*;

    #[test]
    #[ignore = "hiện thông báo thật lên màn hình"]
    fn real_notification_is_shown() {
        let desktop = Desktop::default();
        desktop.show("🔴 cổng-trường.vn", "Mất kết nối từ 14:02:10 & <b>chưa</b> có lại").unwrap();
        desktop.show("🟢 cổng-trường.vn", "Có kết nối lại lúc 14:05:20, sau 3 phút 10 giây").unwrap();
        std::thread::sleep(std::time::Duration::from_secs(6));
    }
}
