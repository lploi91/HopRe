//! Thông báo trên màn hình máy này. Mỗi hệ điều hành có một cách làm.

#[cfg(target_os = "linux")]
mod linux;
#[cfg(target_os = "linux")]
pub use linux::{Desktop, LONGEST};

#[cfg(windows)]
mod windows;
#[cfg(windows)]
pub use windows::{Desktop, LONGEST};

#[cfg(test)]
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
