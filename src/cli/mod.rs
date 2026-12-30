//! Bản không cần màn hình: một dịch vụ đo suốt ngày đêm, và các lệnh để điều khiển nó.

pub mod args;
mod client;
pub mod server;
pub mod table;
pub mod view;

pub use client::main;
