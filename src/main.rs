// Trên Windows, chương trình có cửa sổ thì không cần thêm cửa sổ dòng lệnh. Bản debug vẫn giữ nó để đọc được lỗi.
#![cfg_attr(all(windows, not(debug_assertions)), windows_subsystem = "windows")]

#[cfg(windows)]
mod diary;
#[cfg(windows)]
mod window;

use egui::{CentralPanel, Context, Frame, Theme, Ui, ViewportBuilder, ViewportCommand};
use hopre::NAME;
use hopre::history::History;
use hopre::home::{Home, data_dir, pictures_dir};
use hopre::lang::{Lang, set_lang};
use hopre::monitor::{LiveNetwork, Monitor};
use hopre::send::LiveCarrier;
use hopre::ui::export::Studio;
use hopre::ui::{App, theme};
use hopre::{tr, trf};
use std::process::Command;
use std::sync::{Arc, OnceLock};
use std::time::Duration;

/// Trùng tên với tệp `.desktop`, để thanh dock hiện đúng biểu tượng.
const APP_ID: &str = "hopre";
const SIZE: [f32; 2] = [1280.0, 860.0];

#[cfg(windows)]
type Failure = String;
#[cfg(not(windows))]
type Failure = eframe::Error;

/// Nội dung của cửa sổ.
trait Screen {
    fn show(&mut self, ui: &mut Ui);
}

/// Dựng nội dung, ngay trước khi cửa sổ hiện ra.
type Create = Box<dyn FnOnce(&Context) -> Box<dyn Screen>>;

#[cfg(windows)]
fn main() {
    diary::open();
    match open_window() {
        Ok(()) => diary::note("đóng bình thường"),
        Err(error) => diary::fail(&trf!("Không mở được cửa sổ.\n\n{error}", "Cannot open the window.\n\n{error}")),
    }
}

#[cfg(not(windows))]
fn main() -> eframe::Result {
    open_window()
}

fn open_window() -> Result<(), Failure> {
    // Việc đo bắt đầu trước khi có cửa sổ, nên lúc đầu chưa có gì để đánh thức.
    let window = Arc::new(OnceLock::<Context>::new());
    let started = Started::new({
        let window = window.clone();
        move || {
            if let Some(ctx) = window.get() {
                // Đợi một chút để số đo của nhiều đích về gần nhau chỉ tốn một lần vẽ.
                ctx.request_repaint_after(Duration::from_millis(50));
            }
        }
    });

    #[cfg(windows)]
    diary::note(started.as_ref().map_or_else(String::as_str, |_| "mở xong lịch sử đo"));
    let viewport = ViewportBuilder::default().with_title(NAME).with_app_id(APP_ID);
    let viewport = match started {
        Ok(_) => viewport.with_inner_size(SIZE).with_min_inner_size([900.0, 600.0]).with_maximized(outgrows_screen(SIZE)),
        Err(_) => viewport.with_inner_size([560.0, 220.0]),
    };
    let create = move |ctx: &Context| -> Box<dyn Screen> {
        theme::install(ctx);
        if cfg!(target_os = "linux") {
            ctx.options_mut(|options| options.fallback_theme = system_theme());
        }
        let _ = window.set(ctx.clone());
        match started {
            Ok(Started { monitor, history, home }) => {
                let studio = Studio { folder: pictures_dir().unwrap_or_default() };
                Box::new(Running { app: App::new(monitor, history, studio), _home: home })
            }
            Err(reason) => Box::new(Refusal(reason)),
        }
    };
    show(viewport, Box::new(create))
}

#[cfg(windows)]
use window::run as show;

#[cfg(not(windows))]
fn show(viewport: ViewportBuilder, create: Create) -> eframe::Result {
    struct Shown(Box<dyn Screen>);
    impl eframe::App for Shown {
        fn ui(&mut self, ui: &mut Ui, _frame: &mut eframe::Frame) {
            self.0.show(ui);
        }
    }
    let icon = eframe::icon_data::from_png_bytes(include_bytes!("../assets/icon.png")).expect("biểu tượng nhúng sẵn");
    let options = eframe::NativeOptions { viewport: viewport.with_icon(icon), wgpu_options: graphics(), ..Default::default() };
    eframe::run_native(NAME, options, Box::new(|cc| Ok(Box::new(Shown(create(&cc.egui_ctx))))))
}

/// Màn hình không đủ chỗ để cửa sổ cỡ này nằm giữa mà vẫn thấy trọn vẹn. Laptop chạy Windows thường như vậy, và Windows
/// không tự thu cửa sổ lại như GNOME.
#[cfg(windows)]
fn outgrows_screen([width, height]: [f32; 2]) -> bool {
    use windows_sys::Win32::Foundation::RECT;
    use windows_sys::Win32::UI::WindowsAndMessaging::{SPI_GETWORKAREA, SystemParametersInfoW};
    /// Viền hai bên. Theo chiều cao là thanh tiêu đề, và phần thanh tác vụ làm lệch khoảng trống trên dưới.
    const AROUND: [f32; 2] = [16.0, 140.0];
    // Lúc này chương trình chưa báo là tự lo được màn hình có độ phóng, nên Windows trả về kích thước đã quy đổi,
    // cùng đơn vị với kích thước cửa sổ. Thanh tác vụ đã được trừ ra.
    let mut free = RECT::default();
    // SAFETY: `free` đúng kiểu mà yêu cầu này ghi vào.
    let known = unsafe { SystemParametersInfoW(SPI_GETWORKAREA, 0, (&raw mut free).cast(), 0) } != 0;
    let [free_width, free_height] = [free.right - free.left, free.bottom - free.top].map(|side| side as f32);
    known && (free_width < width + AROUND[0] || free_height < height + AROUND[1])
}

#[cfg(not(windows))]
fn outgrows_screen(_: [f32; 2]) -> bool {
    false
}

/// Cửa sổ này mở cả ngày, nên chọn card đồ hoạ ít tốn điện và chiếm ít bộ nhớ của nó.
#[cfg(not(windows))]
fn graphics() -> eframe::WgpuConfiguration {
    use eframe::egui_wgpu::{SurfaceConfig, WgpuConfiguration, WgpuSetup, WgpuSetupCreateNew};
    use eframe::wgpu::{DeviceDescriptor, GlFenceBehavior, MemoryHints, PowerPreference, PresentMode};
    let mut setup = WgpuSetupCreateNew::without_display_handle();
    let describe = setup.device_descriptor;
    setup.power_preference = PowerPreference::LowPower;
    setup.device_descriptor = Arc::new(move |adapter| DeviceDescriptor { memory_hints: MemoryHints::MemoryUsage, ..describe(adapter) });
    // Trước khi đổi cỡ cửa sổ, thư viện vẽ đợi card làm xong việc. Riêng với OpenGL nó chỉ đợi hai giây rồi coi là lỗi, và
    // chương trình sập trên máy có card chậm. OpenGL tự giữ những gì đang vẽ dở nên không cần đợi.
    setup.instance_descriptor.backend_options.gl.fence_behavior = GlFenceBehavior::AutoFinish;
    // Trên Wayland, winit đã đợi màn hình hiện xong khung trước rồi mới cho vẽ khung sau. Nếu card đồ hoạ chờ thêm
    // lần nữa thì GNOME 50 giữ khung cuối lại cho tới khi có việc khác làm màn hình vẽ, và cửa sổ đứng hình.
    let wayland = std::env::var_os("WAYLAND_DISPLAY").is_some_and(|name| !name.is_empty());
    let present_mode = if wayland { PresentMode::AutoNoVsync } else { PresentMode::AutoVsync };
    let surface = SurfaceConfig { present_mode, ..WgpuConfiguration::default().surface };
    WgpuConfiguration { surface, wgpu_setup: WgpuSetup::CreateNew(setup), ..Default::default() }
}

/// Những thứ đã chạy trước khi có cửa sổ.
struct Started {
    monitor: Monitor,
    history: History,
    home: Home,
}

impl Started {
    fn new(wake: impl Fn() + Clone + Send + Sync + 'static) -> Result<Self, String> {
        let dir = data_dir().ok_or(tr!(
            "Không biết thư mục home ở đâu để cất lịch sử đo.",
            "The home folder is unknown, so there is nowhere to keep the history."
        ))?;
        set_lang(Lang::saved(&dir).unwrap_or_default());
        let home = Home::open(&dir)?;
        let broken =
            |error| trf!("Không mở được lịch sử đo {}: {error:#}", "Cannot open the history {}: {error:#}", home.history.display());
        let monitor =
            Monitor::start(&home.history, Arc::new(LiveNetwork), Arc::new(LiveCarrier::default()), wake.clone()).map_err(broken)?;
        let history = History::start(&home.history, wake).map_err(broken)?;
        Ok(Self { monitor, history, home })
    }
}

struct Running {
    app: App,
    /// Phải mở khoá sau khi `app` đã ghi xong những số đo cuối cùng, nên nằm dưới nó.
    _home: Home,
}

impl Screen for Running {
    fn show(&mut self, ui: &mut Ui) {
        self.app.show(ui);
    }
}

/// Cửa sổ nhỏ nói vì sao không mở được chương trình.
struct Refusal(String);

impl Screen for Refusal {
    fn show(&mut self, ui: &mut Ui) {
        let frame = Frame::new().fill(theme::palette(ui).surface).inner_margin(24);
        CentralPanel::default().frame(frame).show(ui, |ui| {
            ui.vertical_centered(|ui| {
                ui.heading(trf!("Chưa mở được {NAME}", "{NAME} could not open"));
                ui.add_space(4.0);
                ui.label(&self.0);
                ui.add_space(12.0);
                if ui.button(tr!("Đóng", "Close")).clicked() {
                    ui.ctx().send_viewport_cmd(ViewportCommand::Close);
                }
            });
        });
    }
}

/// Trên Linux, thư viện cửa sổ không cho biết máy đang dùng nền sáng hay tối, nên phải hỏi GNOME.
fn system_theme() -> Theme {
    let answer = Command::new("gsettings").args(["get", "org.gnome.desktop.interface", "color-scheme"]).output();
    let prefers_dark = answer.is_ok_and(|output| String::from_utf8_lossy(&output.stdout).contains("dark"));
    if prefers_dark { Theme::Dark } else { Theme::Light }
}

#[cfg(all(test, not(windows)))]
mod tests {
    use super::*;

    /// Đã tái hiện bằng card giả chậm ba giây: để như mặc định thì chương trình sập ngay lần đổi cỡ cửa sổ đầu tiên.
    #[test]
    fn slow_opengl_card_does_not_time_out() {
        let eframe::egui_wgpu::WgpuSetup::CreateNew(setup) = graphics().wgpu_setup else { panic!("phải tự chọn card") };
        assert!(setup.instance_descriptor.backend_options.gl.fence_behavior.is_auto_finish());
    }
}
