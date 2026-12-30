//! Sổ ghi các bước lúc mở chương trình trên Windows. Máy nào mở không lên thì tệp này cho biết nó dừng ở đâu.

use hopre::trf;
use hopre::{NAME, home};
use std::fs::File;
use std::io::Write;
use std::sync::OnceLock;
use std::time::Instant;
use windows_sys::Wdk::System::SystemServices::RtlGetVersion;
use windows_sys::Win32::System::Diagnostics::Debug::{EXCEPTION_POINTERS, SetUnhandledExceptionFilter};
use windows_sys::Win32::System::LibraryLoader::GetModuleHandleW;
use windows_sys::Win32::System::SystemInformation::OSVERSIONINFOW;
use windows_sys::Win32::UI::WindowsAndMessaging::{MB_ICONERROR, MessageBoxW};

const FILE: &str = "khoi-dong.txt";
/// Sổ dài hơn chừng này thì viết lại từ đầu.
const FULL: u64 = 64 * 1024;

static DIARY: OnceLock<(Option<File>, Instant)> = OnceLock::new();

/// Mở sổ, và từ đây mọi kiểu sập đều được ghi lại và báo lên màn hình.
pub fn open() {
    let file = home::data_dir().and_then(|dir| {
        std::fs::create_dir_all(&dir).ok()?;
        let path = dir.join(FILE);
        let is_full = path.metadata().is_ok_and(|about| about.len() > FULL);
        if is_full {
            let _ = std::fs::remove_file(&path);
        }
        File::options().append(true).create(true).open(path).ok()
    });
    let _ = DIARY.set((file, Instant::now()));
    let mut system = OSVERSIONINFOW { dwOSVersionInfoSize: size_of::<OSVERSIONINFOW>() as u32, ..Default::default() };
    // SAFETY: `system` đúng kiểu và đã ghi sẵn kích thước như hàm này đòi.
    unsafe { RtlGetVersion(&raw mut system) };
    let OSVERSIONINFOW { dwMajorVersion: major, dwMinorVersion: minor, dwBuildNumber: build, .. } = system;
    let now = chrono::Local::now().format("%d/%m/%Y %H:%M:%S");
    note(&format!("{now}, {NAME} {}, Windows {major}.{minor}.{build}", env!("CARGO_PKG_VERSION")));

    std::panic::set_hook(Box::new(|info| fail(&trf!("Chương trình gặp lỗi.\n\n{info}", "The program ran into an error.\n\n{info}"))));
    // SAFETY: `crashed` sống suốt đời chương trình.
    unsafe { SetUnhandledExceptionFilter(Some(crashed)) };
}

pub fn note(text: &str) {
    if let Some((Some(file), began)) = DIARY.get() {
        let mut file = file;
        let _ = writeln!(file, "{:>6} ms  {}", began.elapsed().as_millis(), text.replace("\n\n", " ").replace('\n', " "));
    }
}

/// Ghi lỗi vào sổ và hiện hộp báo lỗi. Không có cửa sổ dòng lệnh, nên không làm vậy thì chương trình im lặng biến mất.
pub fn fail(text: &str) {
    note(text);
    let place = home::data_dir().map(|dir| {
        trf!("\n\nCác bước lúc mở được ghi ở {}", "\n\nThe steps taken while opening are recorded in {}", dir.join(FILE).display())
    });
    let wide = |text: &str| text.encode_utf16().chain([0]).collect::<Vec<_>>();
    let (text, title) = (wide(&format!("{text}{}", place.unwrap_or_default())), wide(NAME));
    // Hộp thoại tự xử lý sự kiện của cả luồng, nên phải ở luồng riêng để không chạy lồng vào cửa sổ đang hỏng.
    // SAFETY: hai chuỗi đều kết thúc bằng 0 và còn sống cho tới khi hộp thoại đóng.
    let shown = std::thread::spawn(move || unsafe { MessageBoxW(std::ptr::null_mut(), text.as_ptr(), title.as_ptr(), MB_ICONERROR) });
    let _ = shown.join();
}

/// Windows gọi hàm này khi chương trình sập vì lỗi mà Rust không bắt được, ví dụ lỗi trong một thư viện khác bị nạp kèm.
unsafe extern "system" fn crashed(about: *const EXCEPTION_POINTERS) -> i32 {
    /// Bảo Windows đóng chương trình.
    const CLOSE: i32 = 1;
    // SAFETY: Windows đưa con trỏ hợp lệ cho tới khi hàm này trở về.
    let record = unsafe { &*(*about).ExceptionRecord };
    // SAFETY: con trỏ rỗng nghĩa là hỏi về chính tệp đang chạy.
    let start = unsafe { GetModuleHandleW(std::ptr::null()) } as usize;
    let place = (record.ExceptionAddress as usize).wrapping_sub(start);
    fail(&trf!(
        "Chương trình bị Windows dừng, mã {:#010x}, tại {place:#x}.",
        "Windows stopped the program, code {:#010x}, at {place:#x}.",
        record.ExceptionCode
    ));
    CLOSE
}
