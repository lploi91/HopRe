//! Đường đi tới một đích.

pub mod diff;
pub mod tracker;

use std::net::IpAddr;

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct RouteHop {
    /// `None` khi hop chưa bao giờ trả lời.
    pub addr: Option<IpAddr>,
    /// Địa chỉ khác cũng trả lời ở hop này, thường do nhà mạng chia tải.
    pub others: Vec<IpAddr>,
}

impl RouteHop {
    pub fn addresses(&self) -> impl Iterator<Item = IpAddr> {
        self.addr.into_iter().chain(self.others.iter().copied())
    }
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Route {
    /// `hops[0]` là hop 1.
    pub hops: Vec<RouteHop>,
    /// Hop cuối cùng chính là đích.
    pub reached: bool,
}

impl Route {
    /// Địa chỉ chính của hop, chỉ số bắt đầu từ 0.
    pub fn addr(&self, hop: usize) -> Option<IpAddr> {
        self.hops.get(hop)?.addr
    }

    /// Dạng chữ để lưu: các hop cách nhau bằng dấu cách, `*` là im lặng, `|` ngăn các địa chỉ cùng hop.
    pub fn encode(&self) -> String {
        let hop_text = |hop: &RouteHop| {
            let addresses: Vec<_> = hop.addresses().map(|a| a.to_string()).collect();
            if addresses.is_empty() { "*".to_owned() } else { addresses.join("|") }
        };
        self.hops.iter().map(hop_text).collect::<Vec<_>>().join(" ")
    }

    pub fn decode(text: &str, reached: bool) -> Option<Self> {
        let decode_hop = |token: &str| {
            if token == "*" {
                return Some(RouteHop::default());
            }
            let mut addresses = token.split('|').map(|a| a.parse().ok()).collect::<Option<Vec<IpAddr>>>()?;
            Some(RouteHop { addr: Some(addresses.remove(0)), others: addresses })
        };
        Some(Self { hops: text.split_whitespace().map(decode_hop).collect::<Option<_>>()?, reached })
    }
}

/// Cách viết tắt đường đi trong test: `"1 2 * D"` là 10.0.0.1, 10.0.0.2, một hop im lặng, rồi tới đích.
#[cfg(test)]
pub(crate) mod testing {
    use super::*;
    use crate::model::{HopResult, Millis, ReplyKind, Round};
    use std::net::Ipv4Addr;

    pub const DEST: IpAddr = IpAddr::V4(Ipv4Addr::new(9, 9, 9, 9));

    pub fn ip(n: u8) -> IpAddr {
        IpAddr::V4(Ipv4Addr::new(10, 0, 0, n))
    }

    pub fn route(text: &str) -> Route {
        let hops = text.split_whitespace().map(|token| match token {
            "*" => RouteHop::default(),
            "D" => RouteHop { addr: Some(DEST), others: vec![] },
            many => {
                let mut addrs = many.split('|').map(|n| ip(n.parse().unwrap()));
                RouteHop { addr: addrs.next(), others: addrs.collect() }
            }
        });
        Route { hops: hops.collect(), reached: text.ends_with('D') }
    }

    /// Như `route`, thêm `!3` nghĩa là 10.0.0.3 báo không tới được đích. Mọi hop trễ 10 ms.
    pub fn round(at: Millis, text: &str) -> Round {
        let reply = |from, kind| HopResult::Reply { from, rtt_us: 10_000, kind };
        let hops = text.split_whitespace().map(|token| match token {
            "*" => HopResult::Lost,
            "D" => reply(DEST, ReplyKind::Destination),
            other => match other.strip_prefix('!') {
                Some(n) => reply(ip(n.parse().unwrap()), ReplyKind::Unreachable),
                None => reply(ip(other.parse().unwrap()), ReplyKind::Transit),
            },
        });
        Round { at, hops: hops.collect() }
    }
}

#[cfg(test)]
mod tests {
    use super::testing::*;
    use super::*;

    #[test]
    fn encode_round_trips() {
        for text in ["1 2|7 * D", "1 * * 4", "D", ""] {
            let original = route(text);
            assert_eq!(Route::decode(&original.encode(), original.reached), Some(original), "{text:?}");
        }
        assert_eq!(route("1 2|7 * D").encode(), "10.0.0.1 10.0.0.2|10.0.0.7 * 9.9.9.9");
        assert_eq!(Route::decode("10.0.0.1 rác", true), None);
    }
}
