//! Thông báo của Windows, hiện qua một biểu tượng ở khay hệ thống. Cách mới hơn đòi chương trình phải được cài đặt trước.
//!
//! Biểu tượng thuộc về một cửa sổ ẩn, và cửa sổ thuộc về luồng đã tạo ra nó, nên mọi việc ở đây làm trên một luồng riêng.

use super::super::text::cut;
use crate::tr;
use std::ptr::{null, null_mut};
use std::sync::mpsc::{Receiver, Sender, TryRecvError, channel};
use std::sync::{Mutex, PoisonError};
use std::thread::{self, JoinHandle};
use std::time::Duration;
use windows_sys::Win32::Foundation::{HWND, LPARAM, LRESULT, WPARAM};
use windows_sys::Win32::System::LibraryLoader::GetModuleHandleW;
use windows_sys::Win32::System::Threading::GetCurrentProcessId;
use windows_sys::Win32::UI::Shell::{
    NIF_ICON, NIF_INFO, NIF_MESSAGE, NIF_TIP, NIIF_LARGE_ICON, NIIF_USER, NIM_ADD, NIM_DELETE, NIM_MODIFY, NIN_BALLOONUSERCLICK,
    NOTIFYICONDATAW, Shell_NotifyIconW,
};
use windows_sys::Win32::UI::WindowsAndMessaging::{
    CreateWindowExW, DefWindowProcW, DestroyWindow, DispatchMessageW, EnumWindows, GWL_EXSTYLE, GetMessageW, GetSystemMetrics,
    GetWindowLongW, GetWindowThreadProcessId, HICON, HWND_MESSAGE, IMAGE_ICON, IsIconic, IsWindowVisible, LR_SHARED, LoadImageW, MSG,
    PostMessageW, RegisterClassW, SM_CXICON, SM_CXSMICON, SW_RESTORE, SYSTEM_METRICS_INDEX, SetForegroundWindow, ShowWindow, WM_APP,
    WM_LBUTTONUP, WNDCLASSW, WS_EX_TOOLWINDOW,
};
use windows_sys::core::BOOL;

/// Windows nhận tiêu đề và nội dung dài nhất chừng này.
pub const LONGEST: usize = 255;
const LONGEST_TITLE: usize = 63;

/// Gọi luồng của khay hệ thống dậy để xem có yêu cầu mới không.
const WAKE: u32 = WM_APP;
/// Windows gửi về khi người dùng bấm vào biểu tượng hay thông báo.
const CLICKED: u32 = WM_APP + 1;

/// Biểu tượng chỉ có từ lúc hiện thông báo đầu tiên, và mất khi chương trình tắt.
#[derive(Default)]
pub struct Desktop(Mutex<Option<Tray>>);

struct Tray {
    /// Địa chỉ của cửa sổ ẩn. Gửi tin cho cửa sổ của luồng khác thì được phép.
    window: usize,
    requests: Option<Sender<Request>>,
    thread: Option<JoinHandle<()>>,
}

struct Request {
    title: String,
    body: String,
    reply: Sender<bool>,
}

impl Desktop {
    pub fn show(&self, title: &str, body: &str) -> Result<(), String> {
        let mut tray = self.0.lock().unwrap_or_else(PoisonError::into_inner);
        let tray = tray.get_or_insert_with(Tray::start);
        let (reply, shown) = channel();
        let _ = tray.requests.as_ref().map(|requests| requests.send(Request { title: title.into(), body: body.into(), reply }));
        tray.wake();
        // Đóng đầu gửi (luồng đã chết) hay quá lâu thì cũng là không hiện được.
        if shown.recv_timeout(Duration::from_secs(10)).unwrap_or(false) {
            Ok(())
        } else {
            Err(tr!("Windows không hiện được thông báo", "Windows cannot show the notification").into())
        }
    }
}

impl Tray {
    fn start() -> Self {
        let (requests, inbox) = channel();
        let (ready, window) = channel();
        let thread = thread::Builder::new().name("khay-he-thong".into()).spawn(move || run(&ready, &inbox)).ok();
        Self { window: window.recv().unwrap_or(0), requests: Some(requests), thread }
    }

    fn wake(&self) {
        // SAFETY: cửa sổ không còn thì Windows chỉ báo lỗi.
        unsafe { PostMessageW(self.window as HWND, WAKE, 0, 0) };
    }
}

impl Drop for Tray {
    fn drop(&mut self) {
        self.requests = None;
        self.wake();
        if let Some(thread) = self.thread.take().filter(|_| self.window != 0) {
            let _ = thread.join();
        }
    }
}

fn run(ready: &Sender<usize>, requests: &Receiver<Request>) {
    let class = wide("HopReTray");
    // SAFETY: các chuỗi còn sống trong lúc gọi; `on_message` đúng kiểu mà Windows đòi.
    let window = unsafe {
        let module = GetModuleHandleW(null());
        RegisterClassW(&WNDCLASSW {
            lpfnWndProc: Some(on_message),
            hInstance: module,
            lpszClassName: class.as_ptr(),
            ..Default::default()
        });
        CreateWindowExW(0, class.as_ptr(), null(), 0, 0, 0, 0, 0, HWND_MESSAGE, null_mut(), module, null())
    };
    let _ = ready.send(window as usize);
    if window.is_null() {
        return;
    }
    let icon = Icon::new(window);
    let mut message = MSG::default();
    // SAFETY: `message` đúng kiểu mà Windows ghi vào.
    while unsafe { GetMessageW(&mut message, null_mut(), 0, 0) } > 0 {
        if message.message != WAKE {
            // SAFETY: đây là tin Windows vừa đưa.
            unsafe { DispatchMessageW(&message) };
            continue;
        }
        match requests.try_recv() {
            Ok(Request { title, body, reply }) => _ = reply.send(icon.show(&title, &body)),
            Err(TryRecvError::Empty) => {}
            Err(TryRecvError::Disconnected) => break,
        }
    }
    icon.tell(NIM_DELETE, &icon.data);
    // SAFETY: cửa sổ do chính luồng này tạo.
    unsafe { DestroyWindow(window) };
}

/// Biểu tượng ở khay hệ thống.
struct Icon {
    data: NOTIFYICONDATAW,
}

impl Icon {
    fn new(window: HWND) -> Self {
        let mut data = NOTIFYICONDATAW { cbSize: size_of::<NOTIFYICONDATAW>() as u32, hWnd: window, uID: 1, ..Default::default() };
        (data.uCallbackMessage, data.hIcon, data.hBalloonIcon) = (CLICKED, own_icon(SM_CXSMICON), own_icon(SM_CXICON));
        data.szTip = fitted(crate::NAME);
        Self { data }
    }

    fn show(&self, title: &str, body: &str) -> bool {
        let mut data = self.data;
        (data.uFlags, data.dwInfoFlags) = (NIF_INFO, NIIF_USER | NIIF_LARGE_ICON);
        data.szInfoTitle = fitted(&cut(title, LONGEST_TITLE));
        data.szInfo = fitted(&cut(body, LONGEST));
        // Chưa có biểu tượng, hoặc Explorer vừa khởi động lại nên biểu tượng cũ đã mất.
        self.tell(NIM_MODIFY, &data) || self.add() && self.tell(NIM_MODIFY, &data)
    }

    fn add(&self) -> bool {
        self.tell(NIM_ADD, &NOTIFYICONDATAW { uFlags: NIF_ICON | NIF_TIP | NIF_MESSAGE, ..self.data })
    }

    fn tell(&self, what: u32, data: &NOTIFYICONDATAW) -> bool {
        // SAFETY: `data` đầy đủ và còn sống trong lúc gọi.
        unsafe { Shell_NotifyIconW(what, data) != 0 }
    }
}

/// Biểu tượng của chính tệp chương trình, cỡ theo `side`.
fn own_icon(side: SYSTEM_METRICS_INDEX) -> HICON {
    /// Số của biểu tượng trong tệp, do `winresource` đặt.
    const ID: u16 = 1;
    // SAFETY: số nhỏ hơn 65536 ở chỗ tên nghĩa là tìm theo số. Biểu tượng dùng chung thì không phải huỷ.
    unsafe {
        let side = GetSystemMetrics(side);
        LoadImageW(GetModuleHandleW(null()), ID as usize as *const u16, IMAGE_ICON, side, side, LR_SHARED)
    }
}

unsafe extern "system" fn on_message(window: HWND, message: u32, w: WPARAM, l: LPARAM) -> LRESULT {
    if message == CLICKED {
        if matches!(l as u32 & 0xffff, WM_LBUTTONUP | NIN_BALLOONUSERCLICK) {
            raise(main_window());
        }
        return 0;
    }
    // SAFETY: chuyển nguyên những gì Windows đưa.
    unsafe { DefWindowProcW(window, message, w, l) }
}

/// Đưa cửa sổ này lên trên cùng, đang thu nhỏ thì mở lại.
fn raise(window: HWND) {
    // SAFETY: cửa sổ không có hay đã đóng thì các hàm này chỉ báo lỗi.
    unsafe {
        if IsIconic(window) != 0 {
            ShowWindow(window, SW_RESTORE);
        }
        SetForegroundWindow(window);
    }
}

/// Cửa sổ chính của chương trình này, rỗng nếu không thấy.
fn main_window() -> HWND {
    let mut found: HWND = null_mut();
    // SAFETY: `pick` đúng kiểu mà Windows đòi, và `found` còn sống trong lúc gọi.
    unsafe { EnumWindows(Some(pick), &raw mut found as LPARAM) };
    found
}

/// Ghi cửa sổ chính vào `found`. Trả về 0 khi đã tìm thấy, để thôi tìm.
unsafe extern "system" fn pick(window: HWND, found: LPARAM) -> BOOL {
    let mut owner = 0;
    // SAFETY: Windows vừa đưa cửa sổ này; nó đã đóng thì các hàm chỉ báo lỗi. `found` do `main_window` đưa.
    unsafe {
        GetWindowThreadProcessId(window, &mut owner);
        // Cửa sổ không có mặt trên thanh tác vụ, như cửa sổ phụ của winit, thì không phải cửa sổ chính.
        let is_tool = GetWindowLongW(window, GWL_EXSTYLE) as u32 & WS_EX_TOOLWINDOW != 0;
        if owner != GetCurrentProcessId() || IsWindowVisible(window) == 0 || is_tool {
            return 1;
        }
        *(found as *mut HWND) = window;
    }
    0
}

fn wide(text: &str) -> Vec<u16> {
    text.encode_utf16().chain([0]).collect()
}

/// Chữ nằm vừa một ô cỡ `N`, chừa chỗ cho số 0 ở cuối. `text` đã được cắt cho vừa.
fn fitted<const N: usize>(text: &str) -> [u16; N] {
    let mut place = [0; N];
    place[..N - 1].iter_mut().zip(text.encode_utf16()).for_each(|(cell, unit)| *cell = unit);
    place
}

#[cfg(test)]
mod tests {
    use super::*;
    use windows_sys::Win32::UI::WindowsAndMessaging::{WS_EX_NOACTIVATE, WS_MINIMIZE, WS_OVERLAPPEDWINDOW, WS_POPUP, WS_VISIBLE};

    /// Thư viện vẽ cửa sổ có một cửa sổ phụ không ai thấy nhưng mang cờ "đang hiện". Cửa sổ chính bị thu nhỏ thì nằm dưới nó.
    #[test]
    fn helper_window_is_not_the_main_one() {
        let class = wide("STATIC");
        let create = |extra, style| {
            let none = null_mut();
            // SAFETY: `class` là loại cửa sổ có sẵn của Windows, và còn sống trong lúc gọi.
            unsafe { CreateWindowExW(extra, class.as_ptr(), null(), style | WS_VISIBLE, -32000, -32000, 1, 1, none, none, none, null()) }
        };
        let main = create(0, WS_OVERLAPPEDWINDOW | WS_MINIMIZE);
        let helper = create(WS_EX_TOOLWINDOW | WS_EX_NOACTIVATE, WS_POPUP);
        assert!(!main.is_null() && !helper.is_null(), "không tạo được cửa sổ để thử");
        let found = main_window();
        for window in [main, helper] {
            // SAFETY: cửa sổ do chính luồng này tạo.
            unsafe { DestroyWindow(window) };
        }
        assert_eq!(found, main);
    }
}
