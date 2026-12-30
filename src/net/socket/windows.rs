//! Hàm gửi ping của Windows, loại mà `tracert` dùng, nên không cần quyền quản trị.
//!
//! Mỗi gói là một yêu cầu chạy nền. Xong việc, Windows gọi [`on_done`] trên đúng luồng đã gửi, và chỉ trong lúc
//! luồng đó ngủ bằng `SleepEx`. Vì vậy mọi thứ ở đây thuộc về một luồng và không cần khoá.
//!
//! Windows tự chọn id và số thứ tự ICMP, nên không giữ được tổng kiểm cố định như bản Linux: ở chỗ nhà mạng chia
//! tải, các gói có thể đi nhiều nhánh. Phần phát hiện đổi đường đã tính tới điều đó.
//!
//! IPv4 và IPv6 có hàm riêng nhưng làm việc như nhau. Wine 10 không có hàm IPv6, nên phần đó chưa chạy thử được.

use super::{Arrival, Stamp, Unsent};
use crate::model::ReplyKind;
use crate::{tr, trf};
use std::cell::RefCell;
use std::ffi::c_void;
use std::io;
use std::net::{IpAddr, Ipv4Addr, Ipv6Addr};
use std::ptr;
use std::rc::{Rc, Weak};
use std::time::{Duration, Instant};
use windows_sys::Win32::Foundation::{
    ERROR_IO_PENDING, GetLastError, HANDLE, INVALID_HANDLE_VALUE, NO_ERROR, RtlNtStatusToDosError, SetLastError,
};
use windows_sys::Win32::NetworkManagement::IpHelper::{
    FreeMibTable, GetIpAddrTable, GetUnicastIpAddressTable, ICMP_ECHO_REPLY, ICMPV6_ECHO_REPLY_LH, IP_DEST_NET_UNREACHABLE,
    IP_DEST_PORT_UNREACHABLE, IP_DEST_SCOPE_MISMATCH, IP_DEST_UNREACHABLE, IP_GENERAL_FAILURE, IP_OPTION_INFORMATION, IP_REQ_TIMED_OUT,
    IP_STATUS_BASE, IP_SUCCESS, IP_TIME_EXCEEDED, IP_TTL_EXPIRED_REASSEM, IP_TTL_EXPIRED_TRANSIT, Icmp6CreateFile, Icmp6ParseReplies,
    Icmp6SendEcho2, IcmpCloseHandle, IcmpCreateFile, IcmpParseReplies, IcmpSendEcho2, MIB_IPADDRROW_XP, MIB_UNICASTIPADDRESS_ROW,
};
use windows_sys::Win32::Networking::WinSock::{AF_INET6, IN6_ADDR, IN6_ADDR_0, SOCKADDR_IN6};
use windows_sys::Win32::System::IO::IO_STATUS_BLOCK;
use windows_sys::Win32::System::Threading::SleepEx;

/// Dài bằng nội dung gói của lệnh `ping`.
const DATA: [u8; 32] = [0; 32];
/// Dài hơn thời gian chờ của lịch đo, vì chính lịch đo mới quyết định gói nào là mất.
const TIMEOUT_MS: u32 = 3000;
/// Nhịp đồng hồ mặc định của Windows, làm tròn lên.
const TICK: Duration = Duration::from_millis(16);

type Inbox = RefCell<Vec<Result<Arrival, Unsent>>>;

pub struct IcmpSocket {
    handle: HANDLE,
    target: IpAddr,
    inbox: Rc<Inbox>,
}

/// Một gói đang bay. Windows giữ địa chỉ của nó, nên chỉ được giải phóng khi Windows đã báo xong.
struct Request {
    seq: u16,
    sent: Instant,
    is_v6: bool,
    /// Windows đã từ chối gói này, nên vùng nhớ thuộc về [`take_back`].
    refused: bool,
    /// Socket có thể đã đóng trước khi có lời báo.
    inbox: Weak<Inbox>,
    reply: Reply,
}

/// Nơi Windows ghi trả lời. Phần sau là chỗ mà Windows đòi cho nội dung gói, 8 byte lỗi ICMP và trạng thái của yêu cầu.
/// Bản 32 bit chạy trên Windows 64 bit thì các cấu trúc của Windows dài hơn ở đây, nên chừa dư.
#[repr(C)]
struct Reply {
    echo: Echo,
    rest: [u8; DATA.len() + 8 + 64],
}

/// Phần nào có nghĩa thì tuỳ gói được gửi bằng hàm nào.
#[repr(C)]
union Echo {
    v4: ICMP_ECHO_REPLY,
    v6: ICMPV6_ECHO_REPLY_LH,
}

impl IcmpSocket {
    pub fn open(target: IpAddr) -> io::Result<Self> {
        // SAFETY: hai hàm này không nhận gì từ chương trình.
        let handle = unsafe { if target.is_ipv6() { Icmp6CreateFile() } else { IcmpCreateFile() } };
        if handle == INVALID_HANDLE_VALUE {
            return Err(io::Error::last_os_error());
        }
        Ok(Self { handle, target, inbox: Rc::default() })
    }

    /// Vùng nhớ của một gói sắp gửi.
    fn request(&self, seq: u16, sent: Instant) -> *mut Request {
        // SAFETY: cả hai kiểu trong `Echo` chỉ gồm số và con trỏ thô, nên toàn số 0 là hợp lệ.
        let reply = Reply { echo: unsafe { std::mem::zeroed() }, rest: [0; _] };
        let is_v6 = self.target.is_ipv6();
        Box::into_raw(Box::new(Request { seq, sent, is_v6, refused: false, inbox: Rc::downgrade(&self.inbox), reply }))
    }

    /// Có lỗi chỉ được báo sau, qua [`IcmpSocket::receive`].
    pub fn send(&self, ttl: u8, seq: u16) -> io::Result<Stamp> {
        let options = IP_OPTION_INFORMATION { Ttl: ttl, ..Default::default() };
        let stamp = Stamp::now();
        let request = self.request(seq, stamp.mono);
        // SAFETY: Windows chép địa chỉ, `options` và `DATA` ngay trong lệnh gọi, và ghi vào `reply` không quá kích thước của nó.
        // Từ đây `request` thuộc về Windows, cho tới khi `on_done` nhận lại.
        let code = unsafe {
            SetLastError(NO_ERROR);
            let (data, length) = (DATA.as_ptr().cast(), DATA.len() as u16);
            let (reply, size) = ((&raw mut (*request).reply).cast(), size_of::<Reply>() as u32);
            let (handle, event, context) = (self.handle, ptr::null_mut(), request.cast());
            let started = match self.target {
                IpAddr::V4(target) => {
                    let target = u32::from_ne_bytes(target.octets());
                    IcmpSendEcho2(handle, event, Some(on_done), context, target, data, length, &options, reply, size, TIMEOUT_MS)
                }
                IpAddr::V6(target) => {
                    // Không nêu địa chỉ gửi đi thì Windows tự chọn, như với IPv4.
                    let (from, to) = (socket_address(Ipv6Addr::UNSPECIFIED), socket_address(target));
                    Icmp6SendEcho2(handle, event, Some(on_done), context, &from, &to, data, length, &options, reply, size, TIMEOUT_MS)
                }
            };
            if started == 0 { GetLastError() } else { NO_ERROR }
        };
        // Không báo lỗi gì thì cũng là đã nhận, và kết quả sẽ tới `on_done`.
        if matches!(code, NO_ERROR | ERROR_IO_PENDING) {
            return Ok(stamp);
        }
        // SAFETY: Windows vừa từ chối `request`, và nó được tạo ra ngay ở trên.
        unsafe { take_back(request) };
        Err(failure(code))
    }

    /// Đợi tối đa `timeout`, trả về ngay khi có tin về một gói.
    pub fn receive(&self, timeout: Duration, out: &mut Vec<Result<Arrival, Unsent>>) -> io::Result<()> {
        // Làm tròn lên, vì làm tròn xuống 0 sẽ thành quay vòng liên tục.
        let ms = timeout.as_micros().div_ceil(1000).min(u16::MAX.into()) as u32;
        // SAFETY: trong lúc ngủ chỉ có `on_done` chạy, và ở đây không đang mượn `inbox`.
        unsafe { SleepEx(ms, 1) };
        out.append(&mut self.inbox.borrow_mut());
        Ok(())
    }
}

impl Drop for IcmpSocket {
    fn drop(&mut self) {
        // SAFETY: `handle` do `open` mở, và chỉ đóng một lần ở đây.
        unsafe { IcmpCloseHandle(self.handle) };
        // Đóng rồi, các gói đang bay vẫn bay tiếp cho tới khi có trả lời hoặc hết giờ. Đợi hết để lấy lại vùng nhớ
        // của chúng. Không ai phải đợi theo, vì mỗi đích có luồng riêng.
        let last_call = Instant::now() + Duration::from_millis(TIMEOUT_MS.into()) + Duration::from_secs(1);
        while Rc::weak_count(&self.inbox) > 0 && Instant::now() < last_call {
            // SAFETY: như trong `receive`.
            unsafe { SleepEx(100, 1) };
        }
    }
}

fn socket_address(addr: Ipv6Addr) -> SOCKADDR_IN6 {
    let sin6_addr = IN6_ADDR { u: IN6_ADDR_0 { Byte: addr.octets() } };
    SOCKADDR_IN6 { sin6_family: AF_INET6, sin6_addr, ..Default::default() }
}

impl Echo {
    /// Ai trả lời, trả lời gì, và mất bao nhiêu mili giây.
    fn read(&self, is_v6: bool) -> (IpAddr, u32, u32) {
        // SAFETY: mọi dãy byte đều là giá trị hợp lệ của cả hai kiểu, và `is_v6` cho biết Windows đã ghi kiểu nào.
        unsafe {
            if is_v6 {
                let echo = self.v6;
                // Từng cặp byte đã theo thứ tự của mạng.
                let pairs = echo.Address.sin6_addr;
                let from = Ipv6Addr::from(pairs.map(u16::from_be));
                (from.into(), echo.Status, echo.RoundTripTime)
            } else {
                let echo = self.v4;
                (Ipv4Addr::from(echo.Address.to_ne_bytes()).into(), echo.Status, echo.RoundTripTime)
            }
        }
    }
}

/// Giải phóng một gói mà Windows từ chối gửi.
///
/// Tài liệu không nói khi đó Windows có còn gọi [`on_done`] hay không. Nếu có thì lời báo đã nằm sẵn trong hàng đợi
/// của luồng này, nên cho nó chạy hết rồi mới giải phóng.
///
/// # Safety
///
/// `request` phải do [`IcmpSocket::request`] tạo ra, và sau lời gọi này không được dùng nữa.
unsafe fn take_back(request: *mut Request) {
    // SAFETY: theo điều kiện trên; `on_done` thấy `refused` thì không đụng tới vùng nhớ này.
    unsafe {
        (*request).refused = true;
        SleepEx(0, 1);
        drop(Box::from_raw(request));
    }
}

/// Windows gọi hàm này khi một gói có trả lời, hết giờ chờ, hoặc không gửi được.
///
/// # Safety
///
/// `context` phải là con trỏ mà [`IcmpSocket::send`] đã giao cho Windows, và mỗi con trỏ chỉ được trả lại một lần.
unsafe extern "system" fn on_done(context: *mut c_void, io: *mut IO_STATUS_BLOCK, _reserved: u32) {
    let woken = Instant::now();
    let request = context.cast::<Request>();
    // SAFETY: theo điều kiện trên.
    let mut request = unsafe {
        if (*request).refused {
            return;
        }
        Box::from_raw(request)
    };
    let Some(inbox) = request.inbox.upgrade() else { return };
    // SAFETY: Windows đã ghi xong vào `reply`, và `io` còn dùng được trong suốt lời gọi này.
    let status = unsafe {
        SetLastError(NO_ERROR);
        let (reply, size) = ((&raw mut request.reply).cast(), size_of::<Reply>() as u32);
        let replies = if request.is_v6 { Icmp6ParseReplies(reply, size) } else { IcmpParseReplies(reply, size) };
        match (replies, GetLastError()) {
            (1.., _) => request.reply.echo.read(request.is_v6).1,
            // Có lỗi chỉ được ghi trong trạng thái của yêu cầu, chẳng hạn khi không có quyền gửi.
            (0, NO_ERROR) => match RtlNtStatusToDosError((*io).Anonymous.Status) {
                NO_ERROR => IP_REQ_TIMED_OUT,
                code => code,
            },
            (0, code) => code,
        }
    };
    let seq = request.seq;
    let (from, _, whole_ms) = request.reply.echo.read(request.is_v6);
    let news = match outcome(status) {
        // Router đầu tiên chết thì chính máy này tự báo "không tới được". Đó không phải là trả lời.
        Outcome::Reply(ReplyKind::Unreachable) if from.is_unspecified() || is_this_machine(from) => return,
        Outcome::Reply(kind) => Ok(Arrival { seq, from, kind, wall_ns: None, mono: arrived_at(request.sent, woken, whole_ms) }),
        Outcome::Silence => return,
        Outcome::NotSent => Err(Unsent { seq, error: failure(status) }),
    };
    inbox.borrow_mut().push(news);
}

/// Windows cho biết điều gì về một gói.
#[derive(Debug, PartialEq, Eq)]
enum Outcome {
    Reply(ReplyKind),
    Silence,
    NotSent,
}

fn outcome(status: u32) -> Outcome {
    match status {
        IP_SUCCESS => Outcome::Reply(ReplyKind::Destination),
        IP_TTL_EXPIRED_TRANSIT | IP_TTL_EXPIRED_REASSEM | IP_TIME_EXCEEDED => Outcome::Reply(ReplyKind::Transit),
        // Hai mã sau chỉ có ở IPv6.
        IP_DEST_NET_UNREACHABLE..=IP_DEST_PORT_UNREACHABLE | IP_DEST_UNREACHABLE | IP_DEST_SCOPE_MISMATCH => {
            Outcome::Reply(ReplyKind::Unreachable)
        }
        IP_REQ_TIMED_OUT => Outcome::Silence,
        _ => Outcome::NotSent,
    }
}

/// Đồng hồ của chương trình chi tiết hơn số mili giây chẵn mà Windows cho biết, trừ khi chương trình bị đánh thức muộn.
/// Chừa thêm một nhịp vì không chắc bản Windows nào cũng đếm tới từng mili giây.
fn arrived_at(sent: Instant, woken: Instant, whole_ms: u32) -> Instant {
    match whole_ms {
        // Có thể là dưới một mili giây, cũng có thể là Windows không ghi.
        0 => woken,
        _ => woken.min(sent + Duration::from_millis(whole_ms.into()) + TICK),
    }
}

/// Mã của hàm gửi ping trùng số với mã của Winsock nhưng khác nghĩa, nên không nhờ Windows diễn giải được.
fn failure(code: u32) -> io::Error {
    match code {
        IP_GENERAL_FAILURE => io::Error::other(tr!(
            "Windows báo lỗi chung. Kiểm tra dây mạng, Wi-Fi, VPN hoặc tường lửa.",
            "Windows reported a general failure. Check the cable, Wi-Fi, VPN or firewall."
        )),
        IP_STATUS_BASE..IP_GENERAL_FAILURE => io::Error::other(trf!("Windows báo mã lỗi {code}", "Windows reported error code {code}")),
        _ => io::Error::from_raw_os_error(code as i32),
    }
}

/// Không thử mở cổng như bản Linux, vì tường lửa của Windows sẽ hỏi người dùng có cho phép không.
fn is_this_machine(addr: IpAddr) -> bool {
    match addr {
        IpAddr::V4(addr) => has_ipv4(addr),
        IpAddr::V6(addr) => has_ipv6(addr),
    }
}

fn has_ipv6(addr: Ipv6Addr) -> bool {
    let mut table = ptr::null_mut();
    // SAFETY: khi thành công, Windows đặt vào `table` một bảng có đúng `NumEntries` hàng, và bảng đó là của chương trình
    // cho tới khi được trả lại. Hỏi riêng IPv6 nên phần địa chỉ của mỗi hàng là loại IPv6.
    unsafe {
        if GetUnicastIpAddressTable(AF_INET6, &mut table) != NO_ERROR {
            return false;
        }
        let first = (&raw const (*table).Table).cast::<MIB_UNICASTIPADDRESS_ROW>();
        let is_ours = (0..(*table).NumEntries as usize).any(|row| (*first.add(row)).Address.Ipv6.sin6_addr.u.Byte == addr.octets());
        FreeMibTable(table.cast());
        is_ours
    }
}

fn has_ipv4(addr: Ipv4Addr) -> bool {
    // Bảng gồm toàn số 32 bit: số hàng, rồi tới các hàng, mỗi hàng mở đầu bằng địa chỉ.
    const ROW: usize = size_of::<MIB_IPADDRROW_XP>() / size_of::<u32>();
    let mut table = [0u32; 4096];
    let mut size = size_of_val(&table) as u32;
    // SAFETY: Windows không ghi quá `size` byte.
    let code = unsafe { GetIpAddrTable(table.as_mut_ptr().cast(), &mut size, 0) };
    let (rows, _) = table[1..].as_chunks::<ROW>();
    code == NO_ERROR && rows.iter().take(table[0] as usize).any(|row| row[0].to_ne_bytes() == addr.octets())
}

#[cfg(test)]
mod tests {
    use super::*;
    use windows_sys::Win32::Foundation::{ERROR_ACCESS_DENIED, ERROR_HOST_UNREACHABLE, ERROR_NETWORK_UNREACHABLE};
    use windows_sys::Win32::NetworkManagement::IpHelper::{IP_BUF_TOO_SMALL, IP_DEST_HOST_UNREACHABLE, IP_DEST_PROT_UNREACHABLE};
    use windows_sys::Win32::System::Threading::{GetCurrentThread, QueueUserAPC};

    #[test]
    fn status_codes_are_understood() {
        use Outcome::{NotSent, Reply, Silence};
        for (status, expected) in [
            (IP_SUCCESS, Reply(ReplyKind::Destination)),
            (IP_TTL_EXPIRED_TRANSIT, Reply(ReplyKind::Transit)),
            (IP_TTL_EXPIRED_REASSEM, Reply(ReplyKind::Transit)),
            (IP_DEST_NET_UNREACHABLE, Reply(ReplyKind::Unreachable)),
            (IP_DEST_HOST_UNREACHABLE, Reply(ReplyKind::Unreachable)),
            (IP_DEST_PROT_UNREACHABLE, Reply(ReplyKind::Unreachable)),
            (IP_DEST_PORT_UNREACHABLE, Reply(ReplyKind::Unreachable)),
            (IP_TIME_EXCEEDED, Reply(ReplyKind::Transit)),
            (IP_DEST_UNREACHABLE, Reply(ReplyKind::Unreachable)),
            (IP_DEST_SCOPE_MISMATCH, Reply(ReplyKind::Unreachable)),
            (IP_REQ_TIMED_OUT, Silence),
            (IP_GENERAL_FAILURE, NotSent),
            (IP_BUF_TOO_SMALL, NotSent),
            (ERROR_NETWORK_UNREACHABLE, NotSent),
        ] {
            assert_eq!(outcome(status), expected, "mã {status}");
        }
    }

    #[test]
    fn failures_say_what_to_check() {
        use io::ErrorKind::{HostUnreachable, NetworkUnreachable, PermissionDenied};
        for (code, kind) in [
            (ERROR_NETWORK_UNREACHABLE, NetworkUnreachable),
            (ERROR_HOST_UNREACHABLE, HostUnreachable),
            (ERROR_ACCESS_DENIED, PermissionDenied),
        ] {
            assert_eq!(failure(code).kind(), kind, "mã {code}");
        }
        // Windows trả mã này cả khi mất mạng lẫn khi tường lửa chặn, nên phải nhắc cả hai.
        let general = failure(IP_GENERAL_FAILURE).to_string();
        assert!(general.contains("Wi-Fi") && general.contains("tường lửa"), "{general}");
        // 11001 theo Winsock là "không tìm thấy máy", ở đây lại là "vùng nhớ quá nhỏ".
        assert_eq!(failure(IP_BUF_TOO_SMALL).to_string(), "Windows báo mã lỗi 11001");
    }

    #[test]
    fn waking_up_late_is_not_latency() {
        let sent = Instant::now();
        let after = |ms| sent + Duration::from_millis(ms);
        assert_eq!(arrived_at(sent, after(12), 11), after(12), "bình thường thì đồng hồ của chương trình chính xác hơn");
        assert_eq!(arrived_at(sent, after(26), 15), after(26), "Windows có thể đếm theo nhịp 15,6 ms nên báo ít hơn thật");
        assert!(arrived_at(sent, after(500), 11) < after(30), "chương trình bị treo nửa giây không phải là mạng chậm");
        assert_eq!(arrived_at(sent, after(40), 0), after(40), "Windows không ghi thời gian thì chỉ còn đồng hồ của chương trình");
    }

    #[test]
    fn knows_its_own_addresses() {
        for (addr, is_ours) in [("127.0.0.1", true), ("192.0.2.1", false), ("::1", true), ("2001:db8::1", false)] {
            assert_eq!(is_this_machine(addr.parse().unwrap()), is_ours, "{addr}");
        }
    }

    /// Dãy byte này theo đúng cách sắp xếp mà tài liệu của Windows mô tả, viết ra từng byte để không dựa vào thư viện.
    #[test]
    fn ipv6_reply_is_read() {
        let mut bytes = [0u8; size_of::<Echo>()];
        // Cổng (2 byte), nhãn luồng (4), địa chỉ (16), mã vùng (4), hai byte trống, trạng thái (4), số mili giây (4).
        bytes[6..22].copy_from_slice(&[0x20, 0x01, 0x0d, 0xb8, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0x12, 0x34]);
        bytes[28..32].copy_from_slice(&IP_TTL_EXPIRED_TRANSIT.to_ne_bytes());
        bytes[32..36].copy_from_slice(&35u32.to_ne_bytes());
        // SAFETY: mọi dãy byte đều là giá trị hợp lệ của `Echo`.
        let echo: Echo = unsafe { std::mem::transmute(bytes) };
        assert_eq!(echo.read(true), ("2001:db8::1234".parse().unwrap(), IP_TTL_EXPIRED_TRANSIT, 35));
        let to = socket_address("2001:db8::1234".parse().unwrap());
        // SAFETY: như trên.
        assert_eq!((to.sin6_family, unsafe { to.sin6_addr.u.Byte }[..4].to_vec()), (23, vec![0x20, 0x01, 0x0d, 0xb8]));
    }

    /// Thiếu hàm hay bị từ chối thì phải thành lỗi có lời, không được sập hay để rơi vùng nhớ.
    #[test]
    fn refused_ipv6_packet_is_an_error() {
        let Ok(socket) = IcmpSocket::open("2001:db8::1".parse().unwrap()) else { return };
        let inbox = socket.inbox.clone();
        let _ = socket.send(64, 1);
        drop(socket);
        assert_eq!(Rc::weak_count(&inbox), 0);
    }

    #[test]
    fn closing_takes_back_every_packet_in_flight() {
        let socket = IcmpSocket::open(Ipv4Addr::LOCALHOST.into()).unwrap();
        let inbox = socket.inbox.clone();
        for seq in 0..3 {
            socket.send(1, seq).unwrap();
        }
        assert_eq!(Rc::weak_count(&inbox), 3, "mỗi gói đang bay giữ một vùng nhớ mà Windows sẽ ghi vào");
        drop(socket);
        assert_eq!(Rc::weak_count(&inbox), 0);
    }

    #[test]
    fn closing_waits_for_packets_that_get_no_answer() {
        // Địa chỉ dành cho tài liệu, không máy nào dùng. Khi không có mạng thì gói bị từ chối ngay, cũng không sao.
        let socket = IcmpSocket::open(Ipv4Addr::new(192, 0, 2, 1).into()).unwrap();
        let inbox = socket.inbox.clone();
        let _ = socket.send(64, 1);
        drop(socket);
        assert_eq!(Rc::weak_count(&inbox), 0);
    }

    /// Mạng thật không tạo ra được tình huống này theo ý muốn, nên tự xếp lời báo vào hàng đợi như Windows vẫn làm.
    #[test]
    fn a_refused_packet_may_still_be_reported() {
        unsafe extern "system" fn report(request: usize) {
            // SAFETY: con trỏ này do `IcmpSocket::request` tạo ra ở dưới.
            unsafe { on_done(request as *mut c_void, &mut IO_STATUS_BLOCK::default(), 0) }
        }
        let socket = IcmpSocket::open(Ipv4Addr::LOCALHOST.into()).unwrap();
        let request = socket.request(1, Instant::now());
        // SAFETY: `report` chạy trên chính luồng này, và chỉ khi luồng ngủ bằng `SleepEx`.
        unsafe {
            assert_ne!(QueueUserAPC(Some(report), GetCurrentThread(), request as usize), 0);
            take_back(request);
            assert_eq!(SleepEx(0, 1), 0, "vẫn còn lời báo trỏ tới vùng nhớ đã giải phóng");
        }
        assert_eq!(Rc::weak_count(&socket.inbox), 0);
        assert!(socket.inbox.borrow().is_empty(), "`send` đã báo gói này hỏng rồi");
    }
}
