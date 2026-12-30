//! Gửi và nhận gói tin.

#[cfg(target_os = "linux")]
mod packet;
pub mod port;
pub mod prober;
pub mod resolve;
pub mod socket;

use crate::model::now_ms;
use crate::{tr, trf};
use prober::{Action, ProbeConfig, Prober, Report};
use socket::IcmpSocket;
use std::io;
use std::net::IpAddr;
use std::sync::atomic::{AtomicBool, AtomicU32, Ordering};
use std::time::{Duration, Instant};

/// Không đợi lâu hơn mức này một lần, để lệnh dừng và đổi nhịp có tác dụng ngay.
const LONGEST_WAIT: Duration = Duration::from_millis(200);

/// Điều khiển một lần đo đang chạy ở luồng khác.
pub struct Control {
    stop: AtomicBool,
    interval_ms: AtomicU32,
}

impl Control {
    pub fn new(interval_ms: u32) -> Self {
        Self { stop: AtomicBool::new(false), interval_ms: AtomicU32::new(interval_ms) }
    }
    pub fn stop(&self) {
        self.stop.store(true, Ordering::Relaxed);
    }
    pub fn is_stopped(&self) -> bool {
        self.stop.load(Ordering::Relaxed)
    }
    pub fn set_interval(&self, ms: u32) {
        self.interval_ms.store(ms, Ordering::Relaxed);
    }
    pub fn interval_ms(&self) -> u32 {
        self.interval_ms.load(Ordering::Relaxed)
    }
}

/// Đo `target` liên tục, chỉ trả về khi được bảo dừng hoặc khi socket hỏng.
pub fn probe(target: IpAddr, control: &Control, report: &mut dyn FnMut(Report)) -> io::Result<()> {
    let socket = IcmpSocket::open(target)?;
    let mut interval_ms = control.interval_ms();
    let config = ProbeConfig { interval: Duration::from_millis(interval_ms.into()), ..ProbeConfig::default() };
    let mut prober = Prober::new(config, Instant::now());
    let mut news = Vec::new();
    while !control.is_stopped() {
        if interval_ms != control.interval_ms() {
            interval_ms = control.interval_ms();
            prober.set_interval(Duration::from_millis(interval_ms.into()), Instant::now());
        }
        match prober.next(Instant::now(), now_ms()) {
            Action::Send { ttl, seq } => match socket.send(ttl, seq) {
                Ok(at) => prober.sent(seq, at),
                Err(error) => prober.send_failed(seq, reason(&error, target)),
            },
            Action::Finished(done) => report(done),
            Action::Wait(until) => {
                let wait = until.saturating_duration_since(Instant::now()).min(LONGEST_WAIT);
                socket.receive(wait, &mut news)?;
                for item in news.drain(..) {
                    match item {
                        Ok(arrival) => prober.received(&arrival),
                        Err(unsent) => prober.send_failed(unsent.seq, reason(&unsent.error, target)),
                    }
                }
            }
        }
    }
    Ok(())
}

/// Vì sao không gửi được gói, nói bằng lời thường.
fn reason(error: &io::Error, target: IpAddr) -> String {
    use io::ErrorKind::{AddrNotAvailable, HostUnreachable, NetworkDown, NetworkUnreachable, PermissionDenied};
    match error.kind() {
        // Mạng chưa có IPv6 thì máy cũng không có địa chỉ nào để gửi đi.
        NetworkUnreachable | HostUnreachable | NetworkDown | AddrNotAvailable if target.is_ipv6() => tr!(
            "Máy này không có đường ra IPv6 tới đích. Nhà mạng hoặc router có thể chưa bật IPv6, hoặc đang mất mạng.",
            "This computer has no IPv6 route to the target. Your provider or router may not have IPv6 enabled, or the network is down."
        )
        .into(),
        NetworkUnreachable | HostUnreachable | NetworkDown => tr!(
            "Máy này không có đường ra mạng tới đích. Kiểm tra dây mạng, Wi-Fi hoặc VPN.",
            "This computer has no network route to the target. Check the cable, Wi-Fi or VPN."
        )
        .into(),
        PermissionDenied => {
            tr!("Tường lửa của máy này đang chặn gói ping.", "The firewall on this computer is blocking ping packets.").into()
        }
        _ => trf!("Không gửi được gói: {error}", "Cannot send packets: {error}"),
    }
}

#[cfg(test)]
pub(crate) mod testing {
    /// Máy không có IPv6 thì không thử được. Wine không có hàm gửi ping IPv6.
    pub fn has_ipv6_ping() -> bool {
        let has = std::net::UdpSocket::bind("[::1]:0").is_ok() && !cfg!(windows);
        if !has {
            eprintln!("BỎ QUA: ở đây không gửi được ping IPv6");
        }
        has
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::model::now_ms;
    use std::net::Ipv4Addr;

    #[cfg(target_os = "linux")]
    #[test]
    fn send_errors_say_what_to_check() {
        use nix::errno::Errno;
        let reason = |code: Errno| super::reason(&code.into(), Ipv4Addr::LOCALHOST.into());
        for code in [Errno::ENETUNREACH, Errno::EHOSTUNREACH, Errno::ENETDOWN] {
            assert_eq!(reason(code), "Máy này không có đường ra mạng tới đích. Kiểm tra dây mạng, Wi-Fi hoặc VPN.");
        }
        for code in [Errno::EPERM, Errno::EACCES] {
            assert_eq!(reason(code), "Tường lửa của máy này đang chặn gói ping.");
        }
        assert!(reason(Errno::ENOBUFS).starts_with("Không gửi được gói: "));
        for code in [Errno::ENETUNREACH, Errno::EADDRNOTAVAIL] {
            let told = super::reason(&code.into(), std::net::Ipv6Addr::LOCALHOST.into());
            assert!(told.contains("IPv6"), "dây mạng vẫn tốt mà nhà mạng chưa có IPv6 là chuyện thường: {told}");
        }
    }

    #[test]
    fn probe_measures_until_told_to_stop() {
        let control = Control::new(50);
        let mut rounds = Vec::new();
        probe(IpAddr::V4(Ipv4Addr::LOCALHOST), &control, &mut |report| {
            assert_eq!(report.send_error, None);
            rounds.push(report.round);
            if rounds.len() == 4 {
                control.stop();
            }
        })
        .unwrap();
        assert_eq!(rounds.len(), 4);
        for round in &rounds {
            assert_eq!(round.hops.len(), 1);
            assert!(round.destination_rtt().is_some_and(|us| us < 50_000));
            assert!((now_ms() - round.at).abs() < 5_000);
        }
        // Vòng đầu dò đủ 30 hop nên dài hơn nhịp 50 ms của test này.
        let gaps: Vec<_> = rounds[1..].windows(2).map(|pair| pair[1].at - pair[0].at).collect();
        assert!(gaps.iter().all(|gap| (40..=90).contains(gap)), "nhịp không đều: {gaps:?}");
    }
}
