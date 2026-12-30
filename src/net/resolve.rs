//! Tên máy và địa chỉ.

use crate::{tr, trf};
use dns_lookup::LookupErrorKind;
use std::io;
use std::net::{IpAddr, Ipv4Addr, Ipv6Addr, ToSocketAddrs, UdpSocket};

/// Đo tên máy qua địa chỉ loại nào.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Family {
    /// IPv4 nếu dùng được, không thì IPv6.
    #[default]
    Auto,
    V4,
    V6,
    /// Mỗi loại một đích, để so sánh hai đường.
    Both,
}

impl Family {
    pub const ALL: [Self; 4] = [Self::Auto, Self::V4, Self::V6, Self::Both];

    pub fn name(self) -> &'static str {
        match self {
            Self::Auto => tr!("Tự chọn", "Auto"),
            Self::V4 => "IPv4",
            Self::V6 => "IPv6",
            Self::Both => tr!("Cả hai", "Both"),
        }
    }

    /// Chọn trong các địa chỉ tìm được, kèm lời báo nếu thiếu loại đang cần. Địa chỉ nên dùng nhất đứng đầu.
    pub fn pick(self, host: &str, found: &[IpAddr]) -> (Vec<IpAddr>, Option<String>) {
        let first = |is_v6: bool| found.iter().copied().find(|addr| addr.is_ipv6() == is_v6);
        let (wanted, missing) = match self {
            Self::Auto => return (found.first().copied().into_iter().collect(), None),
            Self::V4 => (vec![first(false)], "IPv4"),
            Self::V6 => (vec![first(true)], "IPv6"),
            Self::Both => (vec![first(false), first(true)], if first(false).is_none() { "IPv4" } else { "IPv6" }),
        };
        let problem = wanted.contains(&None).then(|| trf!("“{host}” không có địa chỉ {missing}.", "“{host}” has no {missing} address."));
        (wanted.into_iter().flatten().collect(), problem)
    }
}

/// Rút tên máy hoặc địa chỉ IP từ những gì người dùng gõ hay dán vào.
pub fn host_from_input(text: &str) -> Result<String, String> {
    let text = text.trim();
    let rest = text.split_once("://").map_or(text, |(_, rest)| rest);
    let rest = rest.split(['/', '?', '#']).next().unwrap_or_default();
    let rest = rest.rsplit_once('@').map_or(rest, |(_, host)| host);
    if rest.starts_with('[') || rest.matches(':').count() > 1 {
        // Dạng `[địa chỉ]:cổng` là cách viết trong đường link.
        let inside = rest.strip_prefix('[').map_or(rest, |rest| rest.split(']').next().unwrap_or_default());
        return ipv6_from_input(inside);
    }
    let host = rest.split(':').next().unwrap_or_default().trim_end_matches('.').to_lowercase();
    if host.is_empty() {
        return Err(tr!("Hãy nhập tên miền hoặc địa chỉ IP.", "Enter a domain name or an IP address.").into());
    }
    if host.chars().all(|c| c.is_ascii_digit() || c == '.') {
        return match host.parse::<IpAddr>() {
            Ok(_) => Ok(host),
            Err(_) => Err(trf!("Địa chỉ IP “{host}” chưa đúng.", "The IP address “{host}” is not valid.")),
        };
    }
    match idna::domain_to_ascii(&host) {
        Ok(ascii) if is_host_name(&ascii) => Ok(host),
        _ => Err(trf!("“{text}” không phải tên miền hay địa chỉ IP.", "“{text}” is not a domain name or an IP address.")),
    }
}

fn ipv6_from_input(text: &str) -> Result<String, String> {
    let (addr, zone) = text.split_once('%').map_or((text, None), |(addr, zone)| (addr, Some(zone)));
    match addr.parse::<Ipv6Addr>() {
        Ok(addr) if addr.is_unicast_link_local() => Err(trf!(
            "{addr} chỉ dùng được giữa hai máy cắm chung một mạng. Hãy dùng địa chỉ IPv6 khác của máy đó.",
            "{addr} only works between two computers on the same network. Please use another IPv6 address of that computer."
        )),
        // Viết lại theo dạng gọn, để cùng một địa chỉ thì chỉ có một cách viết.
        Ok(addr) if zone.is_none() => Ok(addr.to_canonical().to_string()),
        _ => Err(trf!("Địa chỉ IP “{text}” chưa đúng.", "The IP address “{text}” is not valid.")),
    }
}

fn is_host_name(ascii: &str) -> bool {
    let valid = |label: &str| (1..=63).contains(&label.len()) && label.chars().all(|c| c.is_ascii_alphanumeric() || "-_".contains(c));
    ascii.len() <= 253 && ascii.split('.').all(valid)
}

/// Các địa chỉ của một tên máy. Địa chỉ mà máy này có đường đi tới đứng trước, rồi IPv4 đứng trước IPv6.
pub fn lookup(host: &str) -> Result<Vec<IpAddr>, String> {
    let not_found = || {
        trf!(
            "Không tìm thấy “{host}”. Hãy kiểm tra lại tên hoặc kết nối mạng.",
            "“{host}” was not found. Check the name or your network connection."
        )
    };
    let ascii = idna::domain_to_ascii(host).map_err(|_| not_found())?;
    let mut found = Vec::new();
    for address in (ascii.as_str(), 0).to_socket_addrs().map_err(|_| not_found())? {
        let address = address.ip().to_canonical();
        // Địa chỉ `fe80::` phải kèm tên card mạng mới dùng được.
        let is_local = matches!(address, IpAddr::V6(v6) if v6.is_unicast_link_local());
        if !is_local && !found.contains(&address) {
            found.push(address);
        }
    }
    best_first(&mut found, has_route);
    if found.is_empty() {
        Err(trf!(
            "“{host}” chỉ có địa chỉ dùng trong một mạng, không đo được.",
            "“{host}” only has addresses for use inside a local network, so it cannot be measured."
        ))
    } else {
        Ok(found)
    }
}

fn best_first(found: &mut [IpAddr], has_route: impl Fn(IpAddr) -> bool) {
    found.sort_by_cached_key(|address| (!has_route(*address), address.is_ipv6()));
}

/// Nối một cổng UDP chỉ làm hệ điều hành chọn đường đi, chứ không gửi gói nào.
fn has_route(addr: IpAddr) -> bool {
    let any: IpAddr = if addr.is_ipv6() { Ipv6Addr::UNSPECIFIED.into() } else { Ipv4Addr::UNSPECIFIED.into() };
    UdpSocket::bind((any, 0)).and_then(|socket| socket.connect((addr, 9))).is_ok()
}

/// Tên máy theo DNS ngược. `Ok(None)` là không có tên; `Err` là chưa hỏi được, ví dụ vì mất mạng.
pub fn name_of(addr: IpAddr) -> io::Result<Option<String>> {
    match dns_lookup::lookup_addr(&addr) {
        Ok(name) => Ok(meaningful(addr, name)),
        Err(error) if matches!(error.kind(), LookupErrorKind::NoName | LookupErrorKind::NoData) => Ok(None),
        Err(error) => Err(error.into()),
    }
}

/// Bỏ những câu trả lời không phải là tên: chính địa chỉ đó, `localhost` mà nhà mạng đặt cho router của họ, hoặc chữ có ký tự
/// lạ. Chủ của địa chỉ tự đặt tên này, nên có thể cài vào đó mã điều khiển terminal hay lời đánh lừa.
fn meaningful(addr: IpAddr, name: String) -> Option<String> {
    let is_address = name.parse::<IpAddr>().is_ok();
    let is_placeholder = !addr.is_loopback() && name.split('.').next() == Some("localhost");
    let is_plain = !name.is_empty() && name.chars().all(|letter| letter.is_ascii_alphanumeric() || "-_./".contains(letter));
    (is_plain && !is_address && !is_placeholder).then_some(name)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn meaningless_names_are_dropped() {
        let router = IpAddr::V4(Ipv4Addr::new(203, 0, 113, 9));
        let kept = |name: &str| meaningful(router, name.into());
        assert_eq!(kept("core1.nhamang.vn"), Some("core1.nhamang.vn".into()));
        assert_eq!(kept("203.0.113.9"), None, "không có tên thì hệ điều hành trả lại chính địa chỉ đó");
        assert_eq!([kept("localhost"), kept("localhost.localdomain")], [None, None], "có nhà mạng đặt tên này cho mọi router");
        for hostile in ["a\u{1b}[2J.vn", "a.vn\nb", "192.0.2.1 vẫn tốt", "\u{202e}nv.a", "=1+1", "<b>", ""] {
            assert_eq!(kept(hostile), None, "{hostile:?}: chủ của địa chỉ đặt tên gì cũng được");
        }
        assert_eq!(kept("9.0/25.113_a-b.vn"), Some("9.0/25.113_a-b.vn".into()));
        assert_eq!(meaningful(IpAddr::V4(Ipv4Addr::LOCALHOST), "localhost".into()), Some("localhost".into()));
    }

    #[test]
    fn family_is_chosen() {
        let (four, six) = ("192.0.2.1".parse().unwrap(), "2001:db8::1".parse().unwrap());
        let pick = |family: Family, found: &[IpAddr]| {
            let (chosen, problem) = family.pick("a.vn", found);
            (chosen, problem.unwrap_or_default())
        };
        let fine = |chosen: &[IpAddr]| (chosen.to_vec(), String::new());
        let lacks = |chosen: &[IpAddr], what: &str| (chosen.to_vec(), format!("“a.vn” không có địa chỉ {what}."));
        assert_eq!(pick(Family::Auto, &[six, four]), fine(&[six]), "theo thứ tự đã xếp");
        assert_eq!(pick(Family::V4, &[six, four]), fine(&[four]));
        assert_eq!(pick(Family::V6, &[four, six]), fine(&[six]));
        assert_eq!(pick(Family::Both, &[six, four]), fine(&[four, six]));
        assert_eq!(pick(Family::V6, &[four]), lacks(&[], "IPv6"));
        assert_eq!(pick(Family::Both, &[four]), lacks(&[four], "IPv6"));
        assert_eq!(pick(Family::Both, &[six]), lacks(&[six], "IPv4"));
    }

    #[test]
    fn usable_address_comes_first() {
        let (four, six): (IpAddr, IpAddr) = ("192.0.2.1".parse().unwrap(), "2001:db8::1".parse().unwrap());
        let sorted = |has_route: fn(IpAddr) -> bool| {
            let mut found = [six, four];
            best_first(&mut found, has_route);
            found
        };
        assert_eq!(sorted(|_| true), [four, six]);
        assert_eq!(sorted(|_| false), [four, six], "mất mạng thì vẫn như thường");
        assert_eq!(sorted(|addr| addr.is_ipv6()), [six, four], "mạng chỉ có IPv6");
        assert!(has_route(Ipv4Addr::LOCALHOST.into()));
    }

    #[test]
    fn accepts_what_people_paste() {
        for (input, host) in [
            ("8.8.8.8", "8.8.8.8"),
            ("  vnexpress.net \n", "vnexpress.net"),
            ("https://vnexpress.net/bai-viet?x=1#y", "vnexpress.net"),
            ("ping.example.com:8080", "ping.example.com"),
            ("http://ten:matkhau@host.vn:81/x", "host.vn"),
            ("VnExpress.NET.", "vnexpress.net"),
            ("may-chu_1", "may-chu_1"),
            ("đàlạt.vn", "đàlạt.vn"),
            ("2001:4860:4860::8888", "2001:4860:4860::8888"),
            ("2001:0DB8:0:0::0001", "2001:db8::1"),
            ("[2001:db8::1]", "2001:db8::1"),
            ("https://[2001:db8::1]:8443/x", "2001:db8::1"),
            ("::ffff:8.8.8.8", "8.8.8.8"),
        ] {
            assert_eq!(host_from_input(input).as_deref(), Ok(host), "{input:?}");
        }
    }

    #[test]
    fn refuses_with_a_reason() {
        for (input, reason) in [
            ("", "Hãy nhập"),
            ("   ", "Hãy nhập"),
            ("2001:db8:::1", "Địa chỉ IP"),
            ("2001:db8::1%eth0", "Địa chỉ IP"),
            ("[]", "Địa chỉ IP"),
            ("fe80::1", "chung một mạng"),
            ("fe80::1%eth0", "chung một mạng"),
            ("hai từ", "không phải"),
            // Hệ điều hành hiểu "8.8.8" là 8.8.0.8, gần như chắc chắn không phải ý người gõ.
            ("8.8.8", "Địa chỉ IP"),
            ("256.1.1.1", "Địa chỉ IP"),
            ("a..b", "không phải"),
        ] {
            let error = host_from_input(input).unwrap_err();
            assert!(error.contains(reason), "{input:?} cho ra {error:?}");
        }
    }

    #[test]
    fn looks_up_names_and_addresses() {
        assert_eq!(lookup("127.0.0.1"), Ok(vec![IpAddr::V4(Ipv4Addr::LOCALHOST)]));
        assert_eq!(lookup("::1"), Ok(vec![IpAddr::V6(Ipv6Addr::LOCALHOST)]));
        assert_eq!(lookup("localhost").unwrap()[0], IpAddr::V4(Ipv4Addr::LOCALHOST), "IPv4 dùng được thì đứng trước");
        assert!(lookup("khong-co-that.invalid").unwrap_err().contains("khong-co-that.invalid"));
    }
}
