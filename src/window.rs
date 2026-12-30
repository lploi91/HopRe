//! Cửa sổ trên Windows, vẽ bằng CPU và đưa lên màn hình bằng GDI.
//!
//! Không đụng tới card đồ hoạ: trình điều khiển cũ hoặc hỏng có thể làm chương trình sập hay treo trước khi cửa sổ kịp hiện
//! mà không báo gì. Còn GDI thì máy Windows nào cũng có, kể cả máy ảo và máy điều khiển từ xa.

use crate::{Create, Screen, diary};
use egui::{Color32, Context, RawInput, Vec2, ViewportBuilder, ViewportEvent, ViewportId, ViewportInfo};
#[cfg(not(target_vendor = "win7"))]
use egui_winit::accesskit_winit::{Event as ReaderEvent, WindowEvent as Reader};
use hopre::ui::raster::{self, Textures};
use std::time::{Duration, Instant};
use windows_sys::Win32::Graphics::Gdi::{BI_RGB, BITMAPINFO, BITMAPINFOHEADER, DIB_RGB_COLORS, GetDC, ReleaseDC, SetDIBitsToDevice};
use winit::application::ApplicationHandler;
use winit::dpi::PhysicalSize;
use winit::event::WindowEvent;
use winit::event_loop::{ActiveEventLoop, ControlFlow, EventLoop, EventLoopProxy};
use winit::platform::windows::{IconExtWindows, WindowExtWindows};
use winit::raw_window_handle::{HasWindowHandle, RawWindowHandle};
use winit::window::{Icon, Window, WindowId};

/// Khoảng cách ngắn nhất giữa hai lần vẽ, vừa đủ cho màn hình 60 Hz.
const PACE: Duration = Duration::from_millis(15);
/// Chiều dài nhất của một tấm hoa văn. Vẽ bằng CPU thì không có giới hạn thật, nhưng egui cần một con số.
const LONGEST_TEXTURE: usize = 8192;
/// Mã của biểu tượng trong tệp `.exe`, do `build.rs` đặt.
const ICON: u16 = 1;

/// Mở cửa sổ và chỉ trở về khi nó đã đóng.
pub fn run(viewport: ViewportBuilder, create: Create) -> Result<(), String> {
    let events = EventLoop::with_user_event().build().map_err(|error| error.to_string())?;
    let mut shell = Shell { waiting: Some((viewport, create)), proxy: events.create_proxy(), running: None, failure: None };
    events.run_app(&mut shell).map_err(|error| error.to_string())?;
    shell.failure.map_or(Ok(()), Err)
}

/// Việc từ luồng khác gửi tới cửa sổ.
enum Wake {
    Repaint(Instant),
    /// Từ phần mềm đọc màn hình. Bản cho Windows 7 không có phần này, xem `Cargo.toml`.
    #[cfg(not(target_vendor = "win7"))]
    Reader(ReaderEvent),
}

#[cfg(not(target_vendor = "win7"))]
impl From<ReaderEvent> for Wake {
    fn from(event: ReaderEvent) -> Self {
        Self::Reader(event)
    }
}

struct Shell {
    waiting: Option<(ViewportBuilder, Create)>,
    proxy: EventLoopProxy<Wake>,
    running: Option<Running>,
    failure: Option<String>,
}

struct Running {
    screen: Box<dyn Screen>,
    ctx: Context,
    input: egui_winit::State,
    info: ViewportInfo,
    textures: Textures,
    pixels: Vec<u32>,
    /// Lúc cần vẽ lần tới.
    next: Option<Instant>,
    /// Chưa tới lúc này thì chưa vẽ tiếp.
    rested: Instant,
    window: Window,
}

impl ApplicationHandler<Wake> for Shell {
    fn resumed(&mut self, events: &ActiveEventLoop) {
        let Some((viewport, create)) = self.waiting.take() else { return };
        match Running::open(events, viewport, create, &self.proxy) {
            Ok(running) => self.running.insert(running).appear(events),
            Err(error) => {
                self.failure = Some(error);
                events.exit();
            }
        }
    }

    fn user_event(&mut self, events: &ActiveEventLoop, wake: Wake) {
        let Some(running) = &mut self.running else { return };
        #[cfg(target_vendor = "win7")]
        let _ = events;
        match wake {
            Wake::Repaint(when) => running.wake(when),
            #[cfg(not(target_vendor = "win7"))]
            Wake::Reader(event) => match event.window_event {
                Reader::InitialTreeRequested => {
                    running.ctx.enable_accesskit();
                    running.draw(events);
                }
                Reader::ActionRequested(request) => {
                    running.input.on_accesskit_action_request(request);
                    running.wake(Instant::now());
                }
                Reader::AccessibilityDeactivated => running.ctx.disable_accesskit(),
            },
        }
    }

    fn window_event(&mut self, events: &ActiveEventLoop, _: WindowId, event: WindowEvent) {
        let Some(running) = &mut self.running else { return };
        let response = running.input.on_window_event(&running.window, &event);
        match event {
            WindowEvent::CloseRequested => running.close(events),
            // Đang kéo mép cửa sổ thì phải vẽ ngay, không thì phần mới lộ ra bị trống.
            WindowEvent::RedrawRequested | WindowEvent::Resized(_) => running.draw(events),
            _ if response.repaint => running.wake(Instant::now()),
            _ => {}
        }
    }

    fn about_to_wait(&mut self, events: &ActiveEventLoop) {
        let Some(running) = &mut self.running else { return };
        if running.next.is_some_and(|next| next <= Instant::now()) {
            // Cửa sổ đang thu nhỏ thì Windows bỏ qua yêu cầu này, và tự gọi vẽ khi cửa sổ mở ra lại.
            running.next = None;
            running.window.request_redraw();
        }
        events.set_control_flow(running.next.map_or(ControlFlow::Wait, ControlFlow::WaitUntil));
    }
}

impl Running {
    fn open(events: &ActiveEventLoop, viewport: ViewportBuilder, create: Create, proxy: &EventLoopProxy<Wake>) -> Result<Self, String> {
        let ctx = Context::default();
        ctx.set_embed_viewports(false);
        ctx.options_mut(|options| options.max_passes = 2.try_into().expect("khác 0"));
        // Ẩn cho tới khi vẽ xong khung đầu, để không chớp trắng.
        // Không dùng kéo thả tệp, mà để nó bật thì máy có phần COM bị hỏng sẽ sập ngay ở đây.
        let viewport = centered(events, viewport).with_visible(false).with_drag_and_drop(false);
        let window = egui_winit::create_window(&ctx, events, &viewport).map_err(|error| error.to_string())?;
        let scale = window.scale_factor();
        let icon = |side: f64| Icon::from_resource(ICON, Some(PhysicalSize::new(side * scale, side * scale).cast())).ok();
        window.set_window_icon(icon(16.0));
        window.set_taskbar_icon(icon(32.0));
        let PhysicalSize { width, height } = window.inner_size();
        diary::note(&format!("tạo xong cửa sổ, {width} × {height}, độ phóng {scale}"));

        let mut info = ViewportInfo::default();
        egui_winit::update_viewport_info(&mut info, &ctx, &window, true);
        let theme = events.system_theme();
        #[cfg_attr(target_vendor = "win7", expect(unused_mut))]
        let mut input = egui_winit::State::new(ctx.clone(), ViewportId::ROOT, events, Some(scale as f32), theme, Some(LONGEST_TEXTURE));
        #[cfg(not(target_vendor = "win7"))]
        input.init_accesskit(events, &window, proxy.clone());
        ctx.set_request_repaint_callback({
            // Nhiều luồng cùng gọi, còn đường gửi này thì mỗi lúc chỉ cho một luồng dùng.
            let proxy = std::sync::Mutex::new(proxy.clone());
            move |request| {
                let when = Instant::now().checked_add(request.delay);
                if let (Some(when), Ok(proxy)) = (when, proxy.lock()) {
                    let _ = proxy.send_event(Wake::Repaint(when));
                }
            }
        });
        let screen = create(&ctx);
        let (textures, pixels, rested) = (Textures::default(), Vec::new(), Instant::now());
        Ok(Self { screen, ctx, input, info, textures, pixels, next: None, rested, window })
    }

    /// Vẽ khung đầu rồi mới cho cửa sổ hiện ra.
    fn appear(&mut self, events: &ActiveEventLoop) {
        self.draw(events);
        self.window.set_visible(true);
        self.present();
        diary::note("cửa sổ đã hiện");
    }

    fn wake(&mut self, when: Instant) {
        let when = when.max(self.rested);
        self.next = Some(self.next.map_or(when, |next| next.min(when)));
    }

    fn close(&self, events: &ActiveEventLoop) {
        // Ghi nốt số đo cuối có thể mất một lúc, đừng để người dùng nhìn một cửa sổ đứng hình.
        self.window.set_visible(false);
        events.exit();
    }

    fn draw(&mut self, events: &ActiveEventLoop) {
        let PhysicalSize { width, height } = self.window.inner_size();
        if width == 0 || height == 0 {
            return;
        }
        let began = Instant::now();
        self.next = None;
        egui_winit::update_viewport_info(&mut self.info, &self.ctx, &self.window, false);
        let mut input: RawInput = self.input.take_egui_input(&self.window);
        input.viewports.insert(ViewportId::ROOT, self.info.take());
        let mut output = self.ctx.run_ui(input, |ui| self.screen.show(ui));
        self.input.handle_platform_output_with_event_loop(&self.window, events, output.platform_output);

        self.textures.update(&output.textures_delta);
        let shapes = self.ctx.tessellate(output.shapes, output.pixels_per_point);
        let (width, height) = (width as usize, height as usize);
        self.pixels.resize(width * height, 0);
        raster::paint(&self.textures, &shapes, output.pixels_per_point, Color32::WHITE, width, &mut self.pixels);
        self.textures.free(&output.textures_delta);
        output.textures_delta.clear();
        self.present();

        let commands = output.viewport_output.remove(&ViewportId::ROOT).map(|root| root.commands).unwrap_or_default();
        egui_winit::process_viewport_commands(&self.ctx, &mut self.info, commands, &self.window, &mut Vec::new());
        if self.info.events.contains(&ViewportEvent::Close) {
            self.close(events);
        }
        // Máy yếu vẽ lâu thì nghỉ lâu bằng chừng ấy, để còn chỗ cho việc khác.
        let ended = Instant::now();
        self.rested = (began + PACE).max(ended + (ended - began));
    }

    /// Đưa hình đã vẽ lên cửa sổ.
    fn present(&self) {
        let PhysicalSize { width, height } = self.window.inner_size();
        if self.pixels.is_empty() || self.pixels.len() != width as usize * height as usize {
            return;
        }
        let Ok(RawWindowHandle::Win32(handle)) = self.window.window_handle().map(|handle| handle.as_raw()) else { return };
        let window = handle.hwnd.get() as _;
        let header = BITMAPINFOHEADER {
            biSize: size_of::<BITMAPINFOHEADER>() as u32,
            biWidth: width as i32,
            // Số âm nghĩa là hàng đầu tiên nằm trên cùng.
            biHeight: -(height as i32),
            biPlanes: 1,
            biBitCount: 32,
            biCompression: BI_RGB,
            ..Default::default()
        };
        let info = BITMAPINFO { bmiHeader: header, ..Default::default() };
        let pixels = self.pixels.as_ptr().cast();
        // SAFETY: cửa sổ còn sống vì `self` giữ nó, và `pixels` có đúng số điểm mà `info` nói.
        unsafe {
            let canvas = GetDC(window);
            if !canvas.is_null() {
                SetDIBitsToDevice(canvas, 0, 0, width, height, 0, 0, 0, height, pixels, &raw const info, DIB_RGB_COLORS);
                ReleaseDC(window, canvas);
            }
        }
    }
}

/// Đặt cửa sổ vào giữa màn hình chính, và không cho nó lớn hơn màn hình.
fn centered(events: &ActiveEventLoop, viewport: ViewportBuilder) -> ViewportBuilder {
    let monitor = events.primary_monitor().or_else(|| events.available_monitors().next());
    let (Some(monitor), Some(wanted)) = (monitor, viewport.inner_size) else { return viewport };
    let room = monitor.size().to_logical::<f32>(monitor.scale_factor());
    let room = Vec2::new(room.width, room.height);
    if room.min_elem() <= 0.0 {
        return viewport;
    }
    let size = wanted.min(room);
    viewport.with_inner_size(size).with_position(((room - size) / 2.0).to_pos2())
}
