//! Socket ICMP của Linux.

use super::{Arrival, Stamp, Unsent};
use crate::model::ReplyKind;
use crate::net::packet;
use nix::cmsg_space;
use nix::errno::Errno;
use nix::libc;
use nix::poll::{PollFd, PollFlags, PollTimeout, poll};
use nix::sys::socket::{
    AddressFamily, ControlMessage, ControlMessageOwned, MsgFlags, SockFlag, SockProtocol, SockType, SockaddrStorage, recvmsg, sendmsg,
    setsockopt, socket, sockopt,
};
use nix::sys::time::TimeSpec;
use std::io::{self, IoSlice, IoSliceMut};
use std::net::{IpAddr, Ipv4Addr, SocketAddr, SocketAddrV6, UdpSocket};
use std::os::fd::{AsFd, AsRawFd, OwnedFd};
use std::time::{Duration, Instant};

/// Mỗi lần gửi hỏng chỉ lấy ra được một lỗi ICMP cũ, mà trong lúc gửi lại có thể có thêm lỗi mới về.
const SEND_ATTEMPTS: u32 = 10;

/// Số loại của các gói ICMP. IPv4 và IPv6 đánh số khác nhau.
struct Kinds {
    echo_request: u8,
    echo_reply: u8,
    unreachable: u8,
    time_exceeded: u8,
}

const V4: Kinds = Kinds { echo_request: 8, echo_reply: 0, unreachable: 3, time_exceeded: 11 };
const V6: Kinds = Kinds { echo_request: 128, echo_reply: 129, unreachable: 1, time_exceeded: 3 };

pub struct IcmpSocket {
    fd: OwnedFd,
    target: SocketAddr,
    kinds: &'static Kinds,
}

impl IcmpSocket {
    pub fn open(target: IpAddr) -> io::Result<Self> {
        let flags = SockFlag::SOCK_CLOEXEC | SockFlag::SOCK_NONBLOCK;
        let (family, protocol, kinds) = match target {
            IpAddr::V4(_) => (AddressFamily::Inet, SockProtocol::Icmp, &V4),
            IpAddr::V6(_) => (AddressFamily::Inet6, SockProtocol::IcmpV6, &V6),
        };
        let fd = socket(family, SockType::Datagram, flags, protocol)?;
        match target {
            IpAddr::V4(_) => setsockopt(&fd, sockopt::Ipv4RecvErr, &true)?,
            IpAddr::V6(_) => setsockopt(&fd, sockopt::Ipv6RecvErr, &true)?,
        }
        setsockopt(&fd, sockopt::ReceiveTimestampns, &true)?;
        Ok(Self { fd, target: SocketAddr::new(target, 0), kinds })
    }

    /// Khi một router vừa báo lỗi về gói trước đó, kernel trả lỗi ấy cho lệnh gửi kế tiếp
    /// và *không* gửi gói mới. Phải gọi lại, nếu không sẽ thành mất gói giả.
    pub fn send(&self, ttl: u8, seq: u16) -> io::Result<Stamp> {
        let packet = packet::echo_request(self.kinds.echo_request, seq);
        let ttl = libc::c_int::from(ttl);
        let control = [match self.target {
            SocketAddr::V4(_) => ControlMessage::Ipv4Ttl(&ttl),
            SocketAddr::V6(_) => ControlMessage::Ipv6HopLimit(&ttl),
        }];
        let target = SockaddrStorage::from(self.target);
        let mut attempt = 1;
        loop {
            let stamp = Stamp::now();
            match sendmsg(self.fd.as_raw_fd(), &[IoSlice::new(&packet)], &control, MsgFlags::empty(), Some(&target)) {
                Ok(_) => return Ok(stamp),
                Err(error) if attempt == SEND_ATTEMPTS => return Err(error.into()),
                Err(_) => attempt += 1,
            }
        }
    }

    /// Đợi tối đa `timeout`, trả về ngay khi có gói.
    pub fn receive(&self, timeout: Duration, out: &mut Vec<Result<Arrival, Unsent>>) -> io::Result<()> {
        // `poll` chỉ nhận mili giây chẵn. Làm tròn lên, vì làm tròn xuống 0 sẽ thành quay vòng liên tục.
        let ms = timeout.as_micros().div_ceil(1000).min(u16::MAX.into()) as u16;
        let mut fds = [PollFd::new(self.fd.as_fd(), PollFlags::POLLIN)];
        match poll(&mut fds, PollTimeout::from(ms)) {
            Ok(0) | Err(Errno::EINTR) => return Ok(()),
            Ok(_) => {}
            Err(error) => return Err(error.into()),
        }
        let errors = self.drain(MsgFlags::MSG_ERRQUEUE, out);
        let replies = self.drain(MsgFlags::empty(), out);
        errors.and(replies)
    }

    fn drain(&self, queue: MsgFlags, out: &mut Vec<Result<Arrival, Unsent>>) -> io::Result<()> {
        loop {
            match self.read_one(queue) {
                Ok(arrival) => out.extend(arrival.map(Ok)),
                Err(Errno::EINTR) => {}
                Err(Errno::EBADF | Errno::ENOTSOCK | Errno::EINVAL) => return Err(Errno::last().into()),
                // EAGAIN là đã đọc cạn. Lỗi khác là lỗi ICMP cũ, bản đầy đủ nằm trong hàng đợi lỗi.
                Err(_) => return Ok(()),
            }
        }
    }

    fn read_one(&self, queue: MsgFlags) -> nix::Result<Option<Arrival>> {
        let mut data = [0; 128];
        let mut iov = [IoSliceMut::new(&mut data)];
        let mut space = cmsg_space!(TimeSpec, (libc::sock_extended_err, libc::sockaddr_in6));
        let message = recvmsg::<SockaddrStorage>(self.fd.as_raw_fd(), &mut iov, Some(&mut space), queue | MsgFlags::MSG_DONTWAIT)?;
        let mono = Instant::now();
        let mut wall_ns = None;
        let mut error = None;
        for control in message.cmsgs()? {
            match control {
                ControlMessageOwned::ScmTimestampns(at) => wall_ns = Some(at.tv_sec() * 1_000_000_000 + at.tv_nsec()),
                ControlMessageOwned::Ipv4RecvErr(info, offender) => {
                    let offender = offender.map(|a| SocketAddr::from((Ipv4Addr::from(u32::from_be(a.sin_addr.s_addr)), 0)));
                    error = Some((info, offender));
                }
                ControlMessageOwned::Ipv6RecvErr(info, offender) => {
                    let offender = offender.map(|a| SocketAddrV6::new(a.sin6_addr.s6_addr.into(), 0, 0, a.sin6_scope_id).into());
                    error = Some((info, offender));
                }
                _ => {}
            }
        }
        let (length, sender) = (message.bytes, message.address.as_ref().and_then(address));
        let data = &data[..length];
        let answer = match error {
            Some((info, Some(router))) if [libc::SO_EE_ORIGIN_ICMP, libc::SO_EE_ORIGIN_ICMP6].contains(&info.ee_origin) => {
                if info.ee_type == self.kinds.time_exceeded {
                    Some((router.ip(), ReplyKind::Transit))
                } else if info.ee_type == self.kinds.unreachable && !is_this_machine(router) {
                    // Router đầu tiên chết thì chính máy này tự báo "không tới được". Đó không phải là trả lời.
                    Some((router.ip(), ReplyKind::Unreachable))
                } else {
                    None
                }
            }
            Some(_) => None,
            None if data.first() == Some(&self.kinds.echo_reply) => sender.map(|from| (from, ReplyKind::Destination)),
            None => None,
        };
        Ok(answer.zip(packet::sequence(data)).map(|((from, kind), seq)| Arrival { seq, from, kind, wall_ns, mono }))
    }
}

fn address(from: &SockaddrStorage) -> Option<IpAddr> {
    let v4 = from.as_sockaddr_in().map(|a| a.ip().into());
    v4.or_else(|| from.as_sockaddr_in6().map(|a| a.ip().into()))
}

/// Chỉ địa chỉ của chính máy này mới dùng để mở cổng được. Với địa chỉ `fe80::` thì phải nói rõ card mạng nào.
fn is_this_machine(addr: SocketAddr) -> bool {
    UdpSocket::bind(addr).is_ok()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn knows_its_own_addresses() {
        for (addr, is_ours) in [("127.0.0.1:0", true), ("192.0.2.1:0", false), ("[::1]:0", true), ("[2001:db8::1]:0", false)] {
            assert_eq!(is_this_machine(addr.parse().unwrap()), is_ours, "{addr}");
        }
    }
}
