//! Kiểu dữ liệu dùng chung.

use std::fmt;
use std::net::IpAddr;
use std::time::{SystemTime, UNIX_EPOCH};

/// Thời điểm theo đồng hồ, tính bằng mili giây từ 1970.
pub type Millis = i64;

pub const MAX_HOPS: u8 = 30;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ReplyKind {
    /// Router trên đường đi.
    Transit,
    /// Chính đích trả lời.
    Destination,
    /// Router báo không tới được đích.
    Unreachable,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum HopResult {
    Lost,
    Reply { from: IpAddr, rtt_us: u32, kind: ReplyKind },
}

/// Kết quả của một lần đo tất cả các hop.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Round {
    pub at: Millis,
    /// `hops[0]` là hop 1.
    pub hops: Vec<HopResult>,
}

impl Round {
    pub fn destination_rtt(&self) -> Option<u32> {
        self.hops.iter().find_map(|hop| match hop {
            HopResult::Reply { rtt_us, kind: ReplyKind::Destination, .. } => Some(*rtt_us),
            _ => None,
        })
    }
}

/// Một cổng của đích.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum Port {
    Tcp(u16),
    Udp(u16),
}

impl Port {
    /// Dạng ghi trong cơ sở dữ liệu, như `tcp:443`.
    pub fn code(self) -> String {
        match self {
            Self::Tcp(number) => format!("tcp:{number}"),
            Self::Udp(number) => format!("udp:{number}"),
        }
    }

    pub fn parse(code: &str) -> Option<Self> {
        let (kind, number) = code.split_once(':')?;
        let number = number.parse().ok().filter(|number| *number > 0)?;
        match kind {
            "tcp" => Some(Self::Tcp(number)),
            "udp" => Some(Self::Udp(number)),
            _ => None,
        }
    }
}

impl fmt::Display for Port {
    fn fmt(&self, out: &mut fmt::Formatter) -> fmt::Result {
        match self {
            Self::Tcp(number) => write!(out, "TCP {number}"),
            Self::Udp(number) => write!(out, "UDP {number}"),
        }
    }
}

pub fn now_ms() -> Millis {
    SystemTime::now().duration_since(UNIX_EPOCH).map_or(0, |d| d.as_millis() as Millis)
}
