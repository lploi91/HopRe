//! Theo dõi traceroute tới nhiều đích cùng lúc và so sánh khi đường đi thay đổi.

/// Tên chương trình, như người dùng thấy.
pub const NAME: &str = "HopRe";
/// Trang GitHub của tác giả.
pub const AUTHOR_PAGE: &str = "https://github.com/lploi91";

pub mod alert;
pub mod format;
pub mod history;
pub mod home;
pub mod model;
pub mod monitor;
pub mod net;
pub mod report;
pub mod route;
pub mod send;
pub mod stats;
pub mod store;
pub mod ui;
