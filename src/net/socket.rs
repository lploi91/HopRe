//! Gửi gói ping với số hop tuỳ ý và nhận trả lời, không cần quyền quản trị. Mỗi hệ điều hành có một cách làm.

use crate::model::ReplyKind;
use std::io;
use std::net::IpAddr;
use std::time::{Instant, SystemTime, UNIX_EPOCH};

#[cfg(target_os = "linux")]
mod linux;
#[cfg(target_os = "linux")]
pub use linux::IcmpSocket;

#[cfg(windows)]
mod windows;
#[cfg(windows)]
pub use windows::IcmpSocket;

/// Sai lệch chấp nhận được giữa đồng hồ treo tường và đồng hồ đơn điệu.
const CLOCK_SLACK_NS: i64 = 1_000_000;

/// Lúc gửi một gói, ghi theo cả hai đồng hồ.
#[derive(Clone, Copy, Debug)]
pub struct Stamp {
    pub wall_ns: i64,
    pub mono: Instant,
}

impl Stamp {
    fn now() -> Self {
        let wall = SystemTime::now().duration_since(UNIX_EPOCH).unwrap_or_default();
        Self { wall_ns: wall.as_nanos() as i64, mono: Instant::now() }
    }
}

#[derive(Clone, Copy, Debug)]
pub struct Arrival {
    pub seq: u16,
    pub from: IpAddr,
    pub kind: ReplyKind,
    /// Lúc kernel nhận gói, nếu hệ điều hành cho biết.
    pub wall_ns: Option<i64>,
    /// Lúc chương trình đọc gói, luôn muộn hơn kernel một chút.
    pub mono: Instant,
}

/// Gói mà hệ điều hành đã nhận gửi, nhưng sau đó mới báo là không gửi được.
#[derive(Debug)]
pub struct Unsent {
    pub seq: u16,
    pub error: io::Error,
}

/// Lấy theo mốc nhận của kernel. Nếu đồng hồ hệ thống vừa bị chỉnh thì dùng đồng hồ đơn điệu.
pub fn rtt_us(sent: Stamp, arrival: &Arrival) -> u32 {
    let until_read = arrival.mono.saturating_duration_since(sent.mono).as_nanos() as i64;
    let until_kernel = arrival.wall_ns.map(|wall| wall - sent.wall_ns);
    let ns = until_kernel.filter(|ns| (0..=until_read + CLOCK_SLACK_NS).contains(ns)).unwrap_or(until_read);
    u32::try_from(ns / 1000).unwrap_or(u32::MAX)
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::net::{Ipv4Addr, Ipv6Addr};
    use std::time::Duration;

    fn arrival(wall_ns: i64, mono: Instant) -> Arrival {
        Arrival { seq: 1, from: IpAddr::V4(Ipv4Addr::LOCALHOST), kind: ReplyKind::Transit, wall_ns: Some(wall_ns), mono }
    }

    #[test]
    fn rtt_uses_kernel_time() {
        let mono = Instant::now();
        let sent = Stamp { wall_ns: 1_000_000_000, mono };
        let read_late = arrival(1_012_300_000, mono + Duration::from_millis(50));
        assert_eq!(rtt_us(sent, &read_late), 12_300);
    }

    #[test]
    fn rtt_falls_back_when_clock_jumps() {
        let mono = Instant::now();
        let sent = Stamp { wall_ns: 1_000_000_000, mono };
        for wall_after_jump in [999_000_000, 61_000_000_000] {
            let got = arrival(wall_after_jump, mono + Duration::from_millis(50));
            assert_eq!(rtt_us(sent, &got), 50_000);
        }
    }

    #[test]
    fn loopback_answers() {
        answers_itself(Ipv4Addr::LOCALHOST.into());
    }

    #[test]
    fn ipv6_loopback_answers() {
        if !crate::net::testing::has_ipv6_ping() {
            return;
        }
        answers_itself(Ipv6Addr::LOCALHOST.into());
    }

    fn answers_itself(home: IpAddr) {
        let socket = IcmpSocket::open(home).unwrap();
        socket.send(1, 7).unwrap();
        let mut got = Vec::new();
        socket.receive(Duration::from_secs(1), &mut got).unwrap();
        assert_eq!(got.len(), 1);
        let answer = got[0].as_ref().unwrap();
        assert_eq!((answer.seq, answer.from, answer.kind), (7, home, ReplyKind::Destination));
        assert_eq!(answer.wall_ns.is_some(), cfg!(target_os = "linux"), "Linux phải cho biết mốc thời gian của kernel");
    }
}
