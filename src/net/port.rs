//! Thử một cổng TCP hoặc UDP của đích.

use crate::lang::{Lang, lang};
use crate::model::Port;
use std::io;
use std::net::{IpAddr, Ipv4Addr, Ipv6Addr, SocketAddr, TcpStream, UdpSocket};
use std::time::{Duration, Instant};

/// Quá chừng này mà không có hồi âm thì coi là im lặng. Windows phải thử lại vài lần, mất tới 2 giây, mới chịu báo là
/// cổng từ chối.
pub const PATIENCE: Duration = Duration::from_secs(3);

/// Kết quả một lần thử.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Outcome {
    /// Nối được (TCP), hoặc có trả lời (UDP).
    Open { rtt_us: u32 },
    /// Máy ở đó báo là không có chương trình nào nghe ở cổng này.
    Refused,
    /// Không có hồi âm nào.
    Silent,
    /// Không thử được, vì sao.
    Failed(String),
}

/// Lời nói khi máy đích từ chối. Khác với im lặng, từ chối nghĩa là máy đó còn sống.
pub const REFUSED: &str = "bị từ chối";

const SILENT: &str = "không trả lời";
const FAILED: &str = "không thử được: ";
/// Những lý do không thử được, và cách nói bằng tiếng Anh. Lý do khác thì là lời của hệ điều hành.
const NO_HOST: &str = "không tới được máy đích";
const NO_IPV6: &str = "máy này không có đường ra IPv6";
const NO_NETWORK: &str = "máy này không có đường ra mạng";
const BLOCKED: &str = "tường lửa của máy này chặn";
const ENGLISH: [(&str, &str); 6] = [
    (REFUSED, "refused the connection"),
    (SILENT, "is not responding"),
    (NO_HOST, "the target cannot be reached"),
    (NO_IPV6, "this computer has no IPv6 route"),
    (NO_NETWORK, "this computer has no network route"),
    (BLOCKED, "blocked by the firewall on this computer"),
];

/// Lời của [`Outcome::fault`], bằng tiếng đang dùng.
pub fn translated(fault: &str) -> String {
    let known = |text: &str| ENGLISH.iter().find(|(vi, _)| *vi == text).map_or(text, |(_, en)| en).to_owned();
    match fault.strip_prefix(FAILED) {
        _ if lang() == Lang::Vi => fault.to_owned(),
        Some(reason) => format!("could not be checked: {}", known(reason)),
        None => known(fault),
    }
}

impl Outcome {
    /// Hỏng thế nào, viết ngay sau tên cổng. Luôn là tiếng Việt, vì được ghi vào lịch sử; [`translated`] đổi sang tiếng đang
    /// dùng lúc hiện ra.
    pub fn fault(&self) -> String {
        match self {
            Self::Open { .. } => String::new(),
            Self::Refused => REFUSED.into(),
            Self::Silent => SILENT.into(),
            Self::Failed(reason) => format!("{FAILED}{reason}"),
        }
    }
}

pub fn check(addr: IpAddr, port: Port, patience: Duration) -> Outcome {
    let started = Instant::now();
    let answered = match port {
        // Nối xong thì đóng lại ngay, không gửi gì.
        Port::Tcp(number) => TcpStream::connect_timeout(&SocketAddr::from((addr, number)), patience).map(drop),
        Port::Udp(number) => ask(SocketAddr::from((addr, number)), patience),
    };
    match answered {
        Ok(()) => Outcome::Open { rtt_us: started.elapsed().as_micros().try_into().unwrap_or(u32::MAX) },
        Err(error) => outcome_of(&error, addr),
    }
}

/// Gửi một gói UDP rồi đợi một gói trả lời bất kỳ.
fn ask(addr: SocketAddr, patience: Duration) -> io::Result<()> {
    let any: IpAddr = if addr.is_ipv6() { Ipv6Addr::UNSPECIFIED.into() } else { Ipv4Addr::UNSPECIFIED.into() };
    let socket = UdpSocket::bind((any, 0))?;
    // Nối rồi thì hệ điều hành mới báo lại khi đích từ chối, và gói của máy khác bị bỏ qua.
    socket.connect(addr)?;
    socket.set_read_timeout(Some(patience))?;
    socket.send(question(addr.port()))?;
    // Windows coi gói dài hơn bộ đệm là lỗi.
    socket.recv(&mut vec![0; 1 << 16]).map(drop)
}

/// Phần lớn dịch vụ UDP chỉ trả lời khi được hỏi đúng cách. Cổng lạ thì gửi gói rỗng: đủ để biết có bị từ chối không, mà
/// ít làm phiền nhất.
fn question(port: u16) -> &'static [u8] {
    match port {
        // DNS: địa chỉ của example.com, câu hỏi mà mọi máy chủ đều nhận.
        53 => b"\x50\x41\x01\x00\x00\x01\x00\x00\x00\x00\x00\x00\x07example\x03com\x00\x00\x01\x00\x01",
        // NTP phiên bản 4, máy khách hỏi giờ.
        123 => b"\x23\0\0\0\0\0\0\0\0\0\0\0\0\0\0\0\0\0\0\0\0\0\0\0\0\0\0\0\0\0\0\0\0\0\0\0\0\0\0\0\0\0\0\0\0\0\0\0",
        // STUN: "tôi đang ở địa chỉ nào".
        3478 => b"\x00\x01\x00\x00\x21\x12\xa4\x42HopRe-probe!",
        _ => b"",
    }
}

fn outcome_of(error: &io::Error, addr: IpAddr) -> Outcome {
    use io::ErrorKind::*;
    match error.kind() {
        // Linux và Windows gọi việc UDP bị từ chối bằng hai tên khác nhau.
        ConnectionRefused | ConnectionReset => Outcome::Refused,
        TimedOut | WouldBlock => Outcome::Silent,
        HostUnreachable => Outcome::Failed(NO_HOST.into()),
        // Mạng chưa có IPv6 thì máy cũng không có địa chỉ nào để gửi đi.
        NetworkUnreachable | NetworkDown | AddrNotAvailable if addr.is_ipv6() => Outcome::Failed(NO_IPV6.into()),
        NetworkUnreachable | NetworkDown => Outcome::Failed(NO_NETWORK.into()),
        PermissionDenied => Outcome::Failed(BLOCKED.into()),
        _ => Outcome::Failed(error.to_string()),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::net::TcpListener;
    use std::thread;

    const HOME: IpAddr = IpAddr::V4(Ipv4Addr::LOCALHOST);
    /// Đủ cho máy đang bận, kể cả khi Windows phải thử lại vài lần.
    const LONG: Duration = Duration::from_secs(5);

    #[test]
    fn open_tcp_port() {
        let server = TcpListener::bind((HOME, 0)).unwrap();
        let outcome = check(HOME, Port::Tcp(server.local_addr().unwrap().port()), LONG);
        assert!(matches!(outcome, Outcome::Open { rtt_us } if rtt_us < 1_000_000), "{outcome:?}");
    }

    #[test]
    fn ipv6_ports() {
        let home = IpAddr::V6(Ipv6Addr::LOCALHOST);
        let Ok(server) = TcpListener::bind((home, 0)) else { return eprintln!("BỎ QUA: máy này không có IPv6") };
        let port = server.local_addr().unwrap().port();
        assert!(matches!(check(home, Port::Tcp(port), LONG), Outcome::Open { .. }));
        drop(server);
        assert_eq!(check(home, Port::Tcp(port), LONG), Outcome::Refused);
        let server = UdpSocket::bind((home, 0)).unwrap();
        let port = server.local_addr().unwrap().port();
        let answer = thread::spawn(move || {
            let (_, from) = server.recv_from(&mut [0; 64]).unwrap();
            server.send_to(b"day", from).unwrap();
        });
        assert!(matches!(check(home, Port::Udp(port), LONG), Outcome::Open { .. }));
        answer.join().unwrap();
    }

    #[test]
    fn closed_tcp_port_is_refused() {
        let free = TcpListener::bind((HOME, 0)).unwrap().local_addr().unwrap().port();
        assert_eq!(check(HOME, Port::Tcp(free), LONG), Outcome::Refused);
    }

    /// Hàng đợi của chương trình nghe đã đầy thì Linux làm như không thấy lời xin nối.
    #[cfg(target_os = "linux")]
    #[test]
    fn tcp_port_without_an_answer_is_silent() {
        use nix::sys::socket::{AddressFamily, Backlog, SockFlag, SockType, SockaddrIn, bind, getsockname, listen, socket};
        use std::os::fd::AsRawFd;
        let server = socket(AddressFamily::Inet, SockType::Stream, SockFlag::empty(), None).unwrap();
        bind(server.as_raw_fd(), &SockaddrIn::new(127, 0, 0, 1, 0)).unwrap();
        listen(&server, Backlog::new(0).unwrap()).unwrap();
        let addr = SocketAddr::from((HOME, getsockname::<SockaddrIn>(server.as_raw_fd()).unwrap().port()));
        let _waiting = TcpStream::connect(addr).unwrap();
        let started = Instant::now();
        assert_eq!(check(HOME, Port::Tcp(addr.port()), Duration::from_millis(200)), Outcome::Silent);
        assert!((190..2000).contains(&started.elapsed().as_millis()), "{:?}", started.elapsed());
    }

    /// Máy chủ UDP trả lời đúng một lần, bằng một gói dài; trả về cổng của nó và câu hỏi nó nhận được.
    fn udp_server() -> (u16, thread::JoinHandle<Vec<u8>>) {
        let server = UdpSocket::bind((HOME, 0)).unwrap();
        server.set_read_timeout(Some(LONG)).unwrap();
        let port = server.local_addr().unwrap().port();
        let answer = move || {
            let mut question = vec![0; 1500];
            let (length, from) = server.recv_from(&mut question).unwrap();
            server.send_to(&[7; 1400], from).unwrap();
            question.truncate(length);
            question
        };
        (port, thread::spawn(answer))
    }

    #[test]
    fn udp_port_that_answers() {
        let (port, server) = udp_server();
        let outcome = check(HOME, Port::Udp(port), LONG);
        assert!(matches!(outcome, Outcome::Open { .. }), "{outcome:?}");
        assert_eq!(server.join().unwrap(), b"");
    }

    /// Máy chủ của Wine đọc mất lời từ chối trước khi chương trình kịp đọc. Windows thật thì có báo lại.
    #[cfg(windows)]
    fn is_wine() -> bool {
        use windows_sys::Win32::System::LibraryLoader::{GetModuleHandleA, GetProcAddress};
        // SAFETY: hai chuỗi đều kết thúc bằng số 0, và tiến trình nào cũng nạp sẵn ntdll.
        unsafe { GetProcAddress(GetModuleHandleA(c"ntdll.dll".as_ptr().cast()), c"wine_get_version".as_ptr().cast()).is_some() }
    }

    #[test]
    fn closed_udp_port_is_refused() {
        #[cfg(windows)]
        if is_wine() {
            return eprintln!("BỎ QUA: Wine không cho biết cổng UDP bị từ chối");
        }
        let free = UdpSocket::bind((HOME, 0)).unwrap().local_addr().unwrap().port();
        assert_eq!(check(HOME, Port::Udp(free), LONG), Outcome::Refused);
    }

    #[test]
    fn quiet_udp_port_is_silent() {
        let server = UdpSocket::bind((HOME, 0)).unwrap();
        let started = Instant::now();
        assert_eq!(check(HOME, Port::Udp(server.local_addr().unwrap().port()), Duration::from_millis(100)), Outcome::Silent);
        assert!((90..2000).contains(&started.elapsed().as_millis()), "{:?}", started.elapsed());
    }

    #[test]
    fn dns_ntp_and_stun_questions_are_well_formed() {
        let dns = question(53);
        // Một câu hỏi, xin hỏi giúp tới cùng; tên miền; loại A; lớp IN.
        assert_eq!(dns[2..12], [1, 0, 0, 1, 0, 0, 0, 0, 0, 0]);
        assert_eq!(&dns[12..], b"\x07example\x03com\0\0\x01\0\x01");
        let ntp = question(123);
        // 48 byte; phiên bản 4 (bit 3 tới 5), vai máy khách (3 bit cuối).
        assert_eq!((ntp.len(), ntp[0] >> 3, ntp[0] & 7, &ntp[1..]), (48, 4, 3, &[0; 47][..]));
        let stun = question(3478);
        assert_eq!((stun.len(), &stun[..8]), (20, &[0, 1, 0, 0, 0x21, 0x12, 0xa4, 0x42][..]));
        assert_eq!(question(5060), b"");
    }

    #[test]
    fn failures_say_why() {
        let words = |kind: io::ErrorKind| match outcome_of(&kind.into(), HOME) {
            Outcome::Failed(reason) => reason,
            other => panic!("{other:?}"),
        };
        assert_eq!(words(io::ErrorKind::HostUnreachable), "không tới được máy đích");
        assert_eq!(words(io::ErrorKind::NetworkUnreachable), "máy này không có đường ra mạng");
        let v6 = outcome_of(&io::ErrorKind::NetworkUnreachable.into(), Ipv6Addr::LOCALHOST.into());
        assert_eq!(v6, Outcome::Failed("máy này không có đường ra IPv6".into()));
        assert_eq!(words(io::ErrorKind::PermissionDenied), "tường lửa của máy này chặn");
        assert_eq!(outcome_of(&io::ErrorKind::ConnectionReset.into(), HOME), Outcome::Refused, "Windows nói về UDP như thế này");
        assert_eq!(outcome_of(&io::ErrorKind::TimedOut.into(), HOME), Outcome::Silent, "Windows");
    }
}
