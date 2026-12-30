//! Kiểm thử cả cửa sổ trên dữ liệu dựng sẵn, không mở cửa sổ thật và không dùng mạng.
//! Bộ kiểm thử tự báo hỏng nếu có chữ nào phông không vẽ được.

use egui::accesskit::{Role, Toggled};
use egui::{Color32, Context, FullOutput, Key, Modifiers, Rect, Shape, TexturesDelta, Theme, Vec2, vec2};
use egui_kittest::kittest::{NodeT, Queryable};
use egui_kittest::{Harness, LazyRenderer, TestRenderer};
use hopre::alert::watch::Watch;
use hopre::alert::{Limit, Log, News, Rules, Topic};
use hopre::format;
use hopre::history::History;
use hopre::lang::{Lang, with_lang};
use hopre::model::{HopResult, Millis, Port, ReplyKind, Round, now_ms};
use hopre::monitor::{Monitor, Network};
use hopre::net::{Control, port::Outcome, prober::Report};
use hopre::report::{self, Unit};
use hopre::route::Route;
use hopre::send::book::{self, Account, Book};
use hopre::send::{Address, Carrier, Channel, Contact, Failure, Service, Token};
use hopre::store::Store;
use hopre::ui::export::Studio;
use hopre::ui::raster::{self, Textures};
use hopre::ui::{App, theme};
use image::RgbaImage;
use std::fs::File;
use std::io::{self, BufReader};
use std::net::{IpAddr, Ipv4Addr};
use std::ops::Range;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

const MINUTE: Millis = 60_000;
const HOUR: Millis = 60 * MINUTE;

/// Mạng không bao giờ trả lời; mọi số đo lấy từ dữ liệu dựng sẵn.
#[derive(Default)]
struct Quiet {
    /// Đích này vừa mất kết nối cách đây một phút.
    broken: Option<IpAddr>,
    /// Đang bị giữ thì mạng chưa có tin gì: chưa tìm ra địa chỉ nào, đích `broken` cũng chưa mất kết nối.
    silence: Arc<Mutex<()>>,
}

impl Network for Quiet {
    fn probe(&self, addr: IpAddr, control: &Control, report: &mut dyn FnMut(Report)) -> io::Result<()> {
        if self.broken == Some(addr) {
            drop(self.silence.lock().unwrap());
            let now = now_ms();
            for at in (now - MINUTE..now).step_by(2500) {
                report(Report { round: Round { at, hops: vec![HopResult::Lost; 4] }, send_error: None });
            }
        }
        while !control.is_stopped() {
            std::thread::sleep(Duration::from_millis(5));
        }
        Ok(())
    }
    fn lookup(&self, host: &str) -> Result<Vec<IpAddr>, String> {
        drop(self.silence.lock().unwrap());
        if host == "hai-loai.vn" {
            return Ok(vec!["192.0.2.90".parse().unwrap(), "2001:db8::90".parse().unwrap()]);
        }
        if host == "moi-them.vn" {
            Ok(vec![IpAddr::V4(Ipv4Addr::new(192, 0, 2, 77))])
        } else {
            Err(format!("Không tìm thấy “{host}”."))
        }
    }
    fn name_of(&self, addr: IpAddr) -> io::Result<Option<String>> {
        let names = [("192.168.1.1", "_gateway"), ("203.0.113.9", "static.nhamang-a.vn"), ("198.51.100.13", "core1.nhamang-b.vn")];
        Ok(names.iter().find(|(known, _)| *known == addr.to_string()).map(|(_, name)| (*name).to_owned()))
    }
    fn check(&self, _: IpAddr, port: Port) -> Outcome {
        match port {
            Port::Tcp(443) => Outcome::Open { rtt_us: 12_300 },
            Port::Tcp(25) => Outcome::Refused,
            _ => Outcome::Silent,
        }
    }
}

/// Không gửi tin đi đâu. Vừa nối bot nào thì có ngay hai người nhắn cho bot đó.
#[derive(Default)]
struct Mail {
    /// Bot đang hỏng thế này.
    failure: Mutex<Option<Failure>>,
}

impl Mail {
    fn fail(&self, failure: impl Into<Option<Failure>>) {
        *self.failure.lock().unwrap() = failure.into();
    }
}

impl Carrier for Mail {
    fn deliver(&self, to: &Address, _: &[String]) -> Result<(), Failure> {
        let failure = self.failure.lock().unwrap().clone().filter(|_| *to != Address::Desktop);
        failure.map_or(Ok(()), Err)
    }
    fn bot_name(&self, _: Service, _: &Token) -> Result<String, Failure> {
        Ok("baomang_bot".into())
    }
    fn listen(&self, _: Service, _: &Token, next: &mut i64) -> Result<Vec<Contact>, Failure> {
        let senders = if *next == 0 { vec![("77", "Lan Trần"), ("-100", "Trực mạng")] } else { Vec::new() };
        *next = 1;
        Ok(senders.into_iter().map(|(chat, name)| Contact { chat: chat.into(), name: name.into() }).collect())
    }
}

/// Một chặng lịch sử: từ lúc nào, đi đường nào, mỗi hop trễ thêm bao nhiêu ms, mất bao nhiêu phần trăm ở đích.
struct Leg {
    from: Millis,
    path: &'static str,
    steps: &'static [f32],
    loss: u32,
    /// Lúc này chỉ còn hop đầu trả lời.
    down: Range<Millis>,
}

/// Độ trễ dao động nhẹ và thỉnh thoảng vọt lên, như mạng thật.
fn rounds(leg: &Leg, to: Millis, every: Millis) -> Vec<Round> {
    let mut seed = leg.from as u64 | 1;
    let mut random = move |below: u32| {
        seed = seed.wrapping_mul(6364136223846793005).wrapping_add(1442695040888963407);
        (seed >> 33) as u32 % below
    };
    // Mất lẻ tẻ thì không để ba gói liền nhau cùng mất, vì như thế là một lần mất kết nối.
    let mut streak = 0;
    let addresses: Vec<Option<IpAddr>> = leg.path.split(' ').map(|hop| hop.parse().ok()).collect();
    let measure = |at| {
        let (down, unlucky) = (leg.down.contains(&at), random(100) < leg.loss);
        let lost = unlucky && (streak < 2 || leg.loss == 100);
        streak = if lost || down { streak + 1 } else { 0 };
        let mut total = 0.0;
        let hops = addresses.iter().zip(leg.steps).enumerate().map(|(index, (addr, step))| {
            total += step;
            let is_end = index + 1 == addresses.len();
            let spike = if random(60) == 0 { random(9000) } else { 0 };
            let rtt_us = (total * 1000.0) as u32 + random(700) + spike;
            let kind = if is_end { ReplyKind::Destination } else { ReplyKind::Transit };
            match addr {
                Some(from) if !(is_end && lost || down && index > 0) => HopResult::Reply { from: *from, rtt_us, kind },
                _ => HopResult::Lost,
            }
        });
        Round { at, hops: hops.collect() }
    };
    (leg.from..to).step_by(every as usize).map(measure).collect()
}

fn add_target(store: &mut Store, host: &str, addr: &str, legs: &[Leg], now: Millis) -> i64 {
    let target = store.add_target(host, addr.parse().unwrap(), 2500).unwrap();
    let mut log = Log::new(Vec::new(), store.last_event().unwrap());
    let mut watch = Watch::new(2500, false);
    for (index, leg) in legs.iter().enumerate() {
        let to = legs.get(index + 1).map_or(now, |next| next.from);
        let measured = rounds(leg, to, 2500);
        let last = measured.last().unwrap().at;
        for news in measured.iter().flat_map(|round| watch.round(round)) {
            log.note(target, news);
        }
        let batch: Vec<_> = measured.into_iter().map(|round| (target, Arc::new(round))).collect();
        store.add_rounds(&batch).unwrap();
        let route = store.add_route(target, leg.from, last, index == 0, &Route::decode(leg.path, true).unwrap()).unwrap();
        if index > 0 {
            log.note(target, News::Happened { topic: Topic::Route, at: leg.from, detail: route.to_string() });
        }
    }
    store.save_events(log.iter()).unwrap();
    target
}

const OLD_PATH: &str = "192.168.1.1 10.20.0.1 203.0.113.9 203.0.113.34 * 192.0.2.80";
const NEW_PATH: &str = "192.168.1.1 10.20.0.1 198.51.100.13 198.51.100.77 203.0.113.34 * 192.0.2.80";

fn sample(store: &mut Store, now: Millis) {
    let outage = |minutes: Millis, seconds: Millis| now - minutes * MINUTE..now - minutes * MINUTE + seconds * 1000;
    let old = |from| Leg { from, path: OLD_PATH, steps: &[0.6, 1.8, 2.1, 0.7, 0.0, 1.4], loss: 0, down: outage(200, 432) };
    let new = |from| Leg { from, path: NEW_PATH, steps: &[0.6, 1.8, 9.2, 3.4, 0.9, 0.0, 1.6], loss: 6, down: outage(270, 95) };
    let web = [old(now - 7 * HOUR), new(now - 5 * HOUR), old(now - 4 * HOUR), new(now - 4 * MINUTE)];
    add_target(store, "bao-dien-tu.vn", "192.0.2.80", &web, now);
    let path = "192.168.1.1 10.20.0.1 203.0.113.40 192.0.2.8";
    let dns = Leg { from: now - 2 * HOUR, path, steps: &[0.6, 1.8, 18.0, 8.0], loss: 0, down: outage(40, 250) };
    add_target(store, "192.0.2.8", "192.0.2.8", &[dns], now);
    let path = "192.168.1.1 10.20.0.1 192.0.2.200";
    let office = Leg { from: now - HOUR, path, steps: &[0.6, 1.8, 31.0], loss: 100, down: 0..0 };
    add_target(store, "vpn.van-phong.vn", "192.0.2.200", &[office], now);
}

const MAIL: IpAddr = IpAddr::V4(Ipv4Addr::new(192, 0, 2, 25));

/// Đích đang mất kết nối, khi mạng có [`Quiet::broken`] là [`MAIL`].
fn add_mail_server(store: &mut Store, now: Millis) {
    let path = "192.168.1.1 10.20.0.1 203.0.113.40 192.0.2.25";
    let mail = Leg { from: now - HOUR, path, steps: &[0.6, 1.8, 6.0, 2.0], loss: 0, down: 0..0 };
    add_target(store, "mail.van-phong.vn", &MAIL.to_string(), &[mail], now - MINUTE);
}

struct Window {
    harness: Harness<'static, App>,
    dir: tempfile::TempDir,
    mail: Arc<Mail>,
}

/// Vẽ bằng CPU như bản Windows. Có đặt `against` thì vẽ cả bằng card đồ hoạ, và hai hình phải giống nhau.
#[derive(Default)]
struct Drawer {
    textures: Textures,
    against: Option<LazyRenderer>,
}

impl TestRenderer for Drawer {
    fn handle_delta(&mut self, delta: &mut TexturesDelta) {
        self.textures.update(delta);
        self.textures.free(delta);
        match &mut self.against {
            Some(card) => card.handle_delta(delta),
            None => delta.clear(),
        }
    }

    fn render(&mut self, ctx: &Context, output: &FullOutput) -> Result<RgbaImage, String> {
        let scale = output.pixels_per_point;
        let size = (ctx.content_rect().size() * scale).round();
        let (width, height) = (size.x as usize, size.y as usize);
        let shapes = ctx.tessellate(output.shapes.clone(), scale);
        let mut pixels = vec![0; width * height];
        let began = Instant::now();
        raster::paint(&self.textures, &shapes, scale, Color32::BLACK, width, &mut pixels);
        if std::env::var_os("TIMES").is_some() {
            println!("{width} × {height}: {:.1} ms", began.elapsed().as_secs_f64() * 1000.0);
        }
        let color = |pixel: u32| [(pixel >> 16) as u8, (pixel >> 8) as u8, pixel as u8, 255];
        let image = RgbaImage::from_raw(width as u32, height as u32, pixels.into_iter().flat_map(color).collect()).unwrap();
        if let Some(card) = &mut self.against {
            assert_alike(&image, &card.render(ctx, output)?);
        }
        Ok(image)
    }
}

/// Card đồ hoạ làm tròn khác một chút, và rắc nhiễu để dải màu mịn hơn, nên cho lệch vài phần trong 255.
fn assert_alike(ours: &RgbaImage, card: &RgbaImage) {
    assert_eq!(ours.dimensions(), card.dimensions());
    let gap = |(a, b): (&image::Rgba<u8>, &image::Rgba<u8>)| (0..3).map(|channel| a[channel].abs_diff(b[channel])).max().unwrap();
    let mut gaps: Vec<u8> = ours.pixels().zip(card.pixels()).map(gap).collect();
    gaps.sort_unstable();
    let far = gaps.iter().filter(|gap| **gap > 4).count();
    assert!(far * 10_000 < gaps.len(), "{far} trong {} điểm khác hẳn, nhiều nhất {}", gaps.len(), gaps.last().unwrap());
}

/// Chỉ một test được mở card đồ hoạ: nhiều test cùng mở một lúc thì thư viện Vulkan của hệ thống có thể sập.
#[test]
fn drawing_on_the_cpu_matches_the_graphics_card() {
    for (theme, scale) in [(Theme::Light, 1.0), (Theme::Dark, 1.25)] {
        let against = Some(LazyRenderer::default());
        let dir = tempfile::tempdir().unwrap();
        sample(&mut Store::open(&dir.path().join("history.db")).unwrap(), now_ms());
        let drawer = Drawer { against, ..Drawer::default() };
        let mut window = open_drawn(drawer, scale, Quiet::default(), dir, theme, [1280.0, 800.0]);
        window.wait_for("Hop 7, 192.0.2.80");
        window.harness.render().unwrap();
        window.click("So sánh đồ thị");
        window.harness.run_steps(5);
        window.harness.render().unwrap();
        window.click("Tổng quan");
        window.harness.run_steps(5);
        window.harness.render().unwrap();
    }
}

fn open(theme: Theme, size: impl Into<Vec2>, fill: impl Fn(&mut Store, Millis)) -> Window {
    let dir = tempfile::tempdir().unwrap();
    fill(&mut Store::open(&dir.path().join("history.db")).unwrap(), now_ms());
    open_in(dir, theme, size)
}

/// Mở chương trình trên thư mục dữ liệu đã có.
fn open_in(dir: tempfile::TempDir, theme: Theme, size: impl Into<Vec2>) -> Window {
    open_with(dir, theme, size)
}

fn open_with(dir: tempfile::TempDir, theme: Theme, size: impl Into<Vec2>) -> Window {
    open_on(Quiet::default(), dir, theme, size)
}

fn open_on(network: Quiet, dir: tempfile::TempDir, theme: Theme, size: impl Into<Vec2>) -> Window {
    open_drawn(Drawer::default(), 1.0, network, dir, theme, size)
}

fn open_drawn(drawer: Drawer, scale: f32, network: Quiet, dir: tempfile::TempDir, theme: Theme, size: impl Into<Vec2>) -> Window {
    let path = dir.path().join("history.db");
    let mail = Arc::new(Mail::default());
    let monitor = Monitor::start(&path, Arc::new(network), mail.clone(), || ()).unwrap();
    let history = History::start(&path, || ()).unwrap();
    let builder = Harness::builder()
        .renderer(drawer)
        .with_pixels_per_point(scale)
        .with_size(size)
        .with_theme(theme)
        .with_context_setup(theme::install);
    let studio = Studio { folder: dir.path().join("Ảnh") };
    let harness = builder.build_ui_state(|ui, app: &mut App| app.show(ui), App::new(monitor, history, studio));
    Window { harness, dir, mail }
}

fn sample_window() -> Window {
    let mut window = open(Theme::Light, [1280.0, 800.0], sample);
    window.wait("tên máy", |h| h.query_all_by_label_contains("_gateway").next().is_some());
    window
}

impl Window {
    /// Vẽ lại cho tới khi thấy điều đang đợi, vì dữ liệu đến từ luồng khác.
    fn wait(&mut self, what: &str, ready: impl Fn(&Harness<App>) -> bool) {
        // Rộng tay để máy đang bận thì test vẫn xong; bình thường chỉ đợi một phần của giây.
        let deadline = Instant::now() + Duration::from_secs(20);
        loop {
            self.harness.step();
            if ready(&self.harness) {
                return self.harness.run_steps(2);
            }
            assert!(Instant::now() < deadline, "đợi mãi không thấy: {what}");
            std::thread::sleep(Duration::from_millis(5));
        }
    }
    fn wait_for(&mut self, text: &str) {
        self.wait(text, |h| h.query_all_by_label_contains(text).next().is_some());
    }
    fn click(&mut self, label: &str) {
        self.harness.get_by_label(label).click();
        self.harness.run_steps(3);
    }
    fn count(&self, text: &str) -> usize {
        self.harness.query_all_by_label_contains(text).count()
    }
    fn assert_shown(&self, text: &str) {
        assert!(self.count(text) > 0, "không thấy “{text}”");
    }
}

#[test]
fn shows_targets_and_hops() {
    let window = sample_window();
    for host in ["bao-dien-tu.vn", "192.0.2.8", "vpn.van-phong.vn"] {
        window.assert_shown(host);
    }
    window.assert_shown("Hop 1, 192.168.1.1, _gateway");
    window.assert_shown("Hop 3, 198.51.100.13, core1.nhamang-b.vn");
    window.assert_shown("Hop 6, không trả lời");
    window.assert_shown("Hop 7, 192.0.2.80");
    assert_eq!(window.count("Hop 8,"), 0);
    window.assert_shown("Mất kết nối");
}

#[test]
fn latest_change_is_compared_right_away() {
    let mut window = sample_window();
    window.wait_for("Tới đích chậm hơn");
    window.assert_shown("Khác ở hop 3–4, dài hơn 1 hop");
    window.wait_for("Đường trước: hop 3, 203.0.113.9, static.nhamang-a.vn. Đường sau: hop 3, 198.51.100.13, core1.nhamang-b.vn. Khác");
    window.assert_shown("Đường trước: hop 4, 203.0.113.34. Đường sau: hop 5, 203.0.113.34. Giống");
    let marks: Vec<_> = window.harness.query_all_by_label_contains("Vạch đổi đường lúc").collect();
    assert_eq!(
        marks.iter().map(|mark| mark.accesskit_node().toggled()).collect::<Vec<_>>(),
        [Some(Toggled::True)],
        "vạch của lần đổi đang so sánh phải nổi bật"
    );
}

#[test]
fn clicking_a_change_opens_the_comparison() {
    let mut window = sample_window();
    window.click("6 giờ");
    window.wait("vạch đổi đường", |h| h.query_all_by_label_contains("Vạch đổi đường lúc").count() == 3);
    let marks: Vec<_> = window.harness.query_all_by_label_contains("Vạch đổi đường lúc").collect();
    marks[1].click();
    drop(marks);
    window.harness.run_steps(3);
    window.wait_for("Tới đích nhanh hơn");
    window.assert_shown("Khác ở hop 3–4, ngắn hơn 1 hop");
}

#[test]
fn old_change_brings_the_graph_to_its_time() {
    let mut window = sample_window();
    assert_eq!(window.count("Vạch đổi đường lúc"), 1);
    assert_eq!(window.count("Về hiện tại"), 0);
    let rows: Vec<_> = window.harness.query_all_by_label_contains("Đổi đường lúc").collect();
    assert_eq!(rows.len(), 3);
    rows[2].click();
    drop(rows);
    window.harness.run_steps(3);
    window.wait_for("Về hiện tại");
    window.wait("vạch của lần đổi đó", |h| h.query_all_by_label_contains("Vạch đổi đường lúc").count() == 1);
    window.click("Về hiện tại");
    assert_eq!(window.count("Về hiện tại"), 0);
}

/// Xoá chữ cũ trong một ô rồi gõ chữ mới.
fn retype(window: &mut Window, field: &str, text: &str) {
    window.harness.get_by_label(field).focus();
    window.harness.step();
    window.harness.key_press_modifiers(Modifiers::COMMAND, Key::A);
    window.harness.get_by_label(field).type_text(text);
    window.harness.run_steps(2);
}

#[test]
fn own_range_can_be_typed() {
    let mut window = sample_window();
    let four_hours_ago = format::exact(now_ms() - 4 * HOUR - 30 * MINUTE);
    window.click("Tuỳ chọn");
    window.assert_shown("Từ lúc");
    retype(&mut window, "Từ lúc", "rác");
    window.click("Xem khoảng này");
    window.assert_shown("Chưa hiểu “rác”");
    retype(&mut window, "Từ lúc", &four_hours_ago);
    assert_eq!(window.count("Chưa hiểu"), 0, "sửa lại thì lời báo cũ biến mất");
    window.click("Xem khoảng này");
    assert_eq!(window.count("Từ lúc"), 0, "xong thì đóng lại");
    window.assert_shown("Về hiện tại");
    window.wait("lần đổi đường cách đây 4 giờ", |h| h.query_all_by_label_contains("Vạch đổi đường lúc").count() == 2);
}

#[test]
fn any_two_moments_can_be_compared() {
    let mut window = sample_window();
    window.click("So sánh hai thời điểm");
    window.wait_for("Mốc A");
    let mark = |window: &Window, name: &str| window.harness.get_by_label_contains(name).rect().center();
    let (from, target) = (mark(&window, "Mốc A, lúc"), mark(&window, "Mốc B, lúc") - Vec2::new(60.0, 0.0));
    window.harness.hover_at(from);
    window.harness.drag_at(from);
    window.harness.step();
    window.harness.hover_at(target);
    window.harness.step();
    window.harness.drop_at(target);
    window.harness.run_steps(3);
    assert!((mark(&window, "Mốc A, lúc").x - target.x).abs() < 3.0, "mốc A phải đi theo con trỏ");
    window.wait_for("Hai đường giống nhau, cùng 7 hop");
    window.assert_shown("Mốc A: hop 1, 192.168.1.1, _gateway. Mốc B: hop 1, 192.168.1.1, _gateway. Giống");
}

#[test]
fn every_hop_can_have_its_own_graph() {
    let mut window = sample_window();
    assert_eq!(window.count("Đồ thị hop"), 1);
    window.harness.get_by_label_contains("Hop 3, 198.51.100.13").click();
    window.harness.run_steps(3);
    assert_eq!(window.count("Đồ thị hop"), 2);
    window.click("Tất cả hop");
    assert_eq!(window.count("Đồ thị hop"), 7);
    window.click("Chỉ đích");
    assert_eq!(window.count("Đồ thị hop"), 1);
    window.assert_shown("Đồ thị hop 7");
}

fn toggled(window: &Window, label: &str) -> Option<Toggled> {
    window.harness.get_by_label(label).accesskit_node().toggled()
}

#[test]
fn each_graph_hides_its_own_changes() {
    let mut window = sample_window();
    window.harness.get_by_label_contains("Hop 3, 198.51.100.13").click();
    window.click("6 giờ");
    let ruler = |h: &Harness<App>| h.query_all_by_label_contains("Vạch đổi đường lúc").count();
    window.wait("vạch đổi đường", |h| ruler(h) == 3 && h.query_all_by_label_contains("Đồ thị hop").count() == 2);
    let with_changes = |window: &Window| window.count("3 vạch đổi đường");
    assert_eq!(with_changes(&window), 2);

    window.click("Vạch đổi đường của hop 3");
    assert_eq!(toggled(&window, "Vạch đổi đường của hop 3"), Some(Toggled::False));
    assert_eq!(toggled(&window, "Vạch đổi đường của hop 7, đích"), Some(Toggled::True));
    assert_eq!((with_changes(&window), ruler(&window.harness)), (1, 3), "chỉ đồ thị vừa bấm là ẩn");

    window.click("Vạch đổi đường của hop 7, đích");
    assert_eq!((with_changes(&window), ruler(&window.harness)), (0, 0), "ẩn hết thì các hình thoi phía trên cũng thôi hiện");
    window.click("Vạch đổi đường của hop 3");
    assert_eq!((with_changes(&window), ruler(&window.harness)), (1, 3));
}

#[test]
fn another_target_starts_with_its_changes_shown() {
    let mut window = sample_window();
    window.click("Vạch đổi đường của hop 7, đích");
    assert_eq!(toggled(&window, "Vạch đổi đường của hop 7, đích"), Some(Toggled::False));
    window.harness.get_by_label_contains("192.0.2.8, Ổn định").click();
    window.harness.run_steps(3);
    assert_eq!(toggled(&window, "Vạch đổi đường của hop 4, đích"), Some(Toggled::True));
}

#[test]
fn graph_can_switch_to_another_hop() {
    let mut window = sample_window();
    window.click("Vạch đổi đường của hop 7, đích");
    window.click("Đang vẽ hop 7, đích");
    window.click("Hop 3 198.51.100.13  core1.nhamang-b.vn");
    assert_eq!((window.count("Đồ thị hop"), window.count("Đồ thị hop 3")), (1, 1));
    assert_eq!(toggled(&window, "Vạch đổi đường của hop 3"), Some(Toggled::False), "đổi hop thì vẫn là đồ thị đó");

    window.harness.get_by_label_contains("Hop 7, 192.0.2.80").click();
    window.harness.run_steps(3);
    window.click("Đang vẽ hop 3");
    let taken = window.harness.get_by_label("Hop 7, đích 192.0.2.80");
    assert!(taken.accesskit_node().is_disabled(), "hop đã có đồ thị khác thì không chọn được nữa");
    window.click("Ẩn đồ thị này");
    assert_eq!((window.count("Đồ thị hop"), window.count("Đồ thị hop 7")), (1, 1));
    window.click("Đang vẽ hop 7, đích");
    window.click("Ẩn đồ thị này");
    window.assert_shown("Chưa có đồ thị nào");
}

/// Danh sách hop dài thì phải cuộn, nhưng dòng để ẩn đồ thị vẫn phải thấy và bấm được ngay.
#[test]
fn graph_of_a_long_path_can_be_hidden_right_away() {
    let mut window = open(Theme::Light, [1280.0, 800.0], |store, now| {
        let path =
            "10.0.0.1 10.0.0.2 10.0.0.3 10.0.0.4 10.0.0.5 10.0.0.6 10.0.0.7 10.0.0.8 10.0.0.9 10.0.0.10 10.0.0.11 10.0.0.12 192.0.2.90";
        add_target(store, "xa.vn", "192.0.2.90", &[Leg { from: now - HOUR, path, steps: &[1.0; 13], loss: 0, down: 0..0 }], now);
    });
    window.click("Đang vẽ hop 13, đích");
    window.click("Ẩn đồ thị này");
    window.assert_shown("Chưa có đồ thị nào");
}

#[test]
fn two_graphs_fit_above_the_comparison() {
    let mut window = sample_window();
    window.harness.get_by_label_contains("Hop 3, 198.51.100.13").click();
    window.harness.run_steps(3);
    let floor = window.harness.get_by_label("So sánh hai thời điểm").rect().top();
    let strips: Vec<_> = window.harness.query_all_by_label_contains("Đồ thị hop").map(|strip| strip.rect()).collect();
    assert_eq!(strips.len(), 2);
    assert!(strips.iter().all(|strip| strip.bottom() < floor), "có dải bị khuất: {strips:?}, khu so sánh bắt đầu ở {floor}");
}

/// Mỗi đồ thị trên trang so sánh đang vẽ gì, theo thứ tự.
fn panels(window: &Window) -> Vec<String> {
    let strips = window.harness.query_all_by_label_contains("Đồ thị ").filter_map(|node| node.accesskit_node().label());
    strips
        .filter_map(|label| Some(label.strip_prefix("Đồ thị ")?.split_once(':')?.0.to_owned()))
        .filter(|name| name.contains(", ") || name == "trống")
        .collect()
}

#[test]
fn board_shows_two_to_five_graphs() {
    let mut window = sample_window();
    window.click("So sánh đồ thị");
    let three = ["bao-dien-tu.vn, hop 7, đích", "192.0.2.8, hop 4, đích", "vpn.van-phong.vn, hop 3, đích"];
    assert_eq!(panels(&window), three, "lần đầu thì lấy các đích theo thứ tự trong danh sách");
    window.click("2 đồ thị");
    assert_eq!(panels(&window), three[..2]);
    window.click("5 đồ thị");
    assert_eq!(panels(&window), [&three[..], &["trống", "trống"]].concat());
    window.assert_shown("Thêm đích ở cột bên trái, rồi chọn ở đây");
    window.assert_shown("Trung bình 28,");
    window.assert_shown("Không trả lời lần nào trong");
}

#[test]
fn each_panel_chooses_its_target_and_hop() {
    let mut window = sample_window();
    window.click("So sánh đồ thị");
    window.click("Đồ thị 2 vẽ đích: 192.0.2.8");
    window.click("bao-dien-tu.vn 192.0.2.80");
    window.click("Đồ thị 2 vẽ hop: Hop 7, đích");
    window.click("Hop 3 198.51.100.13  core1.nhamang-b.vn");
    window.click("Vạch đổi đường của đồ thị 2");
    let chosen = ["bao-dien-tu.vn, hop 7, đích", "bao-dien-tu.vn, hop 3", "vpn.van-phong.vn, hop 3, đích"];
    assert_eq!(panels(&window), chosen);

    // Đóng chương trình rồi mở lại thì về đúng trang này, với đúng những lựa chọn ấy.
    let Window { harness, dir, .. } = window;
    drop(harness);
    let mut window = open_in(dir, Theme::Light, [1280.0, 800.0]);
    window.wait("trang so sánh", |h| h.query_by_label("2 đồ thị").is_some());
    assert_eq!(panels(&window), chosen);
    assert_eq!(toggled(&window, "Vạch đổi đường của đồ thị 2"), Some(Toggled::False));
    window.click("Đồ thị 2 vẽ đích: bao-dien-tu.vn");
    window.click("192.0.2.8");
    assert_eq!(panels(&window)[1], "192.0.2.8, hop 4, đích", "sang đích khác thì về đồ thị của đích");
}

#[test]
fn clicking_a_change_on_the_board_opens_the_target() {
    let mut window = sample_window();
    window.harness.get_by_label_contains("192.0.2.8, Ổn định").click();
    window.click("So sánh đồ thị");
    window.click("6 giờ");
    window.wait("vạch đổi đường", |h| h.query_all_by_label_contains("Vạch đổi đường lúc").count() == 3);
    let marks: Vec<_> = window.harness.query_all_by_label_contains("Vạch đổi đường lúc").collect();
    marks[1].click();
    drop(marks);
    window.harness.run_steps(3);
    window.wait_for("Tới đích nhanh hơn");
    window.wait_for("Hop 6, 192.0.2.80");
    assert_eq!(window.count("2 đồ thị"), 0);
}

#[test]
fn deleted_target_leaves_an_empty_panel() {
    let mut window = sample_window();
    window.click("So sánh đồ thị");
    window.harness.get_by_label_contains("192.0.2.8, Ổn định").click();
    window.harness.run_steps(3);
    window.click("Xoá");
    window.click("Xoá hẳn");
    window.wait("đích biến mất", |h| h.query_all_by_label_contains("192.0.2.8, ").next().is_none());
    window.click("So sánh đồ thị");
    assert_eq!(panels(&window), ["bao-dien-tu.vn, hop 7, đích", "trống", "vpn.van-phong.vn, hop 3, đích"]);
    window.assert_shown("Đồ thị 2 vẽ đích: Chọn đích…");
}

/// Chỗ của từng đồ thị trên trang so sánh.
fn strips(window: &Window) -> Vec<Rect> {
    let labelled = window.harness.query_all_by_label_contains("Đồ thị ");
    labelled.filter(|node| node.accesskit_node().role() == Role::Image).map(|node| node.rect()).collect()
}

#[test]
fn five_graphs_fit_a_normal_window() {
    let mut window = open(Theme::Light, [1280.0, 860.0], sample);
    window.click("So sánh đồ thị");
    window.click("5 đồ thị");
    let strips = strips(&window);
    assert_eq!(strips.len(), 5);
    assert!(strips.iter().all(|strip| strip.bottom() <= 852.0 && strip.height() >= 110.0), "{strips:?}");
}

/// Các đồ thị chia nhau vừa hết chỗ trống. Dư ra dù chỉ một phần của điểm ảnh thì thanh cuộn cũng hiện.
#[test]
fn graphs_fill_the_page_without_a_scroll_bar() {
    let mut window = open(Theme::Light, [1280.0, 860.0], sample);
    window.click("So sánh đồ thị");
    for count in 2..=5 {
        window.click(&format!("{count} đồ thị"));
        for height in 860..865 {
            window.harness.set_size(vec2(1280.0, height as f32));
            window.harness.run_steps(2);
            // Dưới cùng còn lề của khung thử, lề của trang và hàng ghi giờ.
            let floor = height as f32 - 8.0 - 12.0 - 20.0;
            let bottom = strips(&window)[count - 1].bottom();
            assert!((floor - 1.0..=floor).contains(&bottom), "{count} đồ thị, cửa sổ cao {height}: {bottom}, chỗ trống tới {floor}");
        }
    }
}

/// Các dòng trong nhật ký, từ trên xuống.
fn journal(window: &Window) -> Vec<String> {
    let mut rows: Vec<_> = window
        .harness
        .query_all_by(|node| node.role() == Role::ListItem)
        .filter_map(|node| Some((node.rect().top(), node.accesskit_node().label().filter(|label| label.contains(", lúc "))?)))
        .collect();
    rows.sort_by(|a, b| a.0.total_cmp(&b.0));
    rows.into_iter().map(|(_, label)| label).collect()
}

#[test]
fn alert_page_lists_rules_and_events() {
    let mut window = sample_window();
    window.click("Cảnh báo");
    let (down, route, slow) = ("mất kết nối", "đổi đường", "độ trễ quá mức");
    let rule = |window: &Window, what: &str| toggled(window, &format!("Báo khi bao-dien-tu.vn {what}"));
    let (on, off) = (Some(Toggled::True), Some(Toggled::False));
    assert_eq!([down, route, slow, "mất gói quá mức"].map(|what| rule(&window, what)), [on, on, off, off]);

    let rows = journal(&window);
    let about = |row: &String| row.split_once(", lúc ").unwrap().0.to_owned();
    let (longer, shorter) =
        ("Đổi đường. Khác ở hop 3–4, dài hơn 1 hop, bao-dien-tu.vn", "Đổi đường. Khác ở hop 3–4, ngắn hơn 1 hop, bao-dien-tu.vn");
    let (lost_dns, lost_web) = ("Mất kết nối, 192.0.2.8", "Mất kết nối, bao-dien-tu.vn");
    assert_eq!(rows.iter().map(about).collect::<Vec<_>>(), [longer, lost_dns, lost_web, shorter, lost_web, longer], "mới nhất ở trên");
    assert!(rows[1].ends_with(", kéo dài 4 phút 10 giây"), "{}", rows[1]);

    window.click("Báo khi bao-dien-tu.vn mất kết nối");
    window.click("Báo khi bao-dien-tu.vn độ trễ quá mức");
    assert_eq!([down, route, slow].map(|what| rule(&window, what)), [off, on, on]);
    // Đóng chương trình rồi mở lại thì vẫn ở trang này, và quy tắc đã sửa còn nguyên.
    let Window { harness, dir, .. } = window;
    drop(harness);
    let window = open_in(dir, Theme::Light, [1280.0, 800.0]);
    assert_eq!([down, route, slow].map(|what| rule(&window, what)), [off, on, on]);
    assert_eq!(journal(&window), rows);
}

#[test]
fn ongoing_outage_is_on_top_and_counted() {
    let dir = tempfile::tempdir().unwrap();
    add_mail_server(&mut Store::open(&dir.path().join("history.db")).unwrap(), now_ms());
    let mut window = open_on(Quiet { broken: Some(MAIL), ..Quiet::default() }, dir, Theme::Light, [1280.0, 800.0]);
    window.wait_for("Cảnh báo, 1 việc đang xảy ra");
    window.harness.get_by_label_contains("Cảnh báo, 1 việc").click();
    window.harness.run_steps(3);
    let rows = journal(&window);
    assert_eq!(rows.len(), 1);
    assert!(rows[0].starts_with("Mất kết nối, mail.van-phong.vn, lúc ") && rows[0].contains("đang xảy ra, đã 1 phút"), "{}", rows[0]);
    window.click("Báo khi mail.van-phong.vn mất kết nối");
    window.wait("thôi đếm việc không cần báo", |h| h.query_all_by_label_contains("việc đang xảy ra").next().is_none());
    assert_eq!(journal(&window).len(), 1, "nhật ký thì vẫn ghi");
}

/// Nhật ký trống chỉ cần một dòng. Có sự việc rồi thì phải cao lên để đọc được, vì phía trên còn nhiều chỗ.
#[test]
fn journal_opens_up_at_the_first_event() {
    let dir = tempfile::tempdir().unwrap();
    add_mail_server(&mut Store::open(&dir.path().join("history.db")).unwrap(), now_ms());
    let network = Quiet { broken: Some(MAIL), ..Quiet::default() };
    let silence = network.silence.clone();
    let held = silence.lock().unwrap();
    let mut window = open_on(network, dir, Theme::Light, [1280.0, 800.0]);
    window.click("Cảnh báo");
    window.assert_shown("Chưa có sự việc nào");
    let height = |window: &Window| 792.0 - window.harness.get_by_label("Nhật ký").rect().top();
    assert!(height(&window) < 100.0, "lúc trống: {}", height(&window));
    drop(held);
    window.wait("sự việc đầu tiên", |h| h.query_all_by_label_contains("Mất kết nối, mail.van-phong.vn, lúc ").next().is_some());
    assert!(height(&window) > 300.0, "có sự việc rồi: {}", height(&window));
}

/// Đóng chương trình rồi đọc quy tắc đã ghi của một đích.
fn saved_rules(window: Window, host: &str) -> Rules {
    let Window { harness, dir, .. } = window;
    drop(harness);
    let store = Store::open(&dir.path().join("history.db")).unwrap();
    let target = store.targets().unwrap().into_iter().find(|target| target.host == host).unwrap();
    store.rules(target.id).unwrap()
}

#[test]
fn level_can_be_typed() {
    let mut window = sample_window();
    window.click("Cảnh báo");
    let level = "Mức độ trễ của 192.0.2.8, ms";
    assert!(window.harness.get_by_label(level).accesskit_node().is_disabled(), "chưa bật thì chưa cần sửa");
    window.click("Báo khi 192.0.2.8 độ trễ quá mức");
    window.click(level);
    window.harness.key_press_modifiers(Modifiers::COMMAND, Key::A);
    window.harness.event(egui::Event::Text("80".into()));
    window.harness.key_press(Key::Enter);
    window.harness.run_steps(3);
    assert_eq!(saved_rules(window, "192.0.2.8").slow, Limit { on: true, value: 80 });
}

#[test]
fn level_can_be_dragged() {
    let mut window = sample_window();
    window.click("Cảnh báo");
    window.click("Báo khi 192.0.2.8 độ trễ quá mức");
    let level = |window: &Window| {
        let node = window.harness.get_by_label("Mức độ trễ của 192.0.2.8, ms");
        (node.rect().center(), node.accesskit_node().numeric_value().unwrap())
    };
    let (from, before) = level(&window);
    window.harness.hover_at(from);
    window.harness.drag_at(from);
    window.harness.step();
    for distance in [20.0, 40.0, 60.0] {
        window.harness.hover_at(from + Vec2::new(distance, 0.0));
        window.harness.step();
    }
    let dragged = level(&window).1;
    assert!(dragged >= before + 40.0, "số phải đi theo con trỏ: từ {before} tới {dragged}");
    window.harness.drop_at(from + Vec2::new(60.0, 0.0));
    window.harness.run_steps(3);
    assert_eq!(saved_rules(window, "192.0.2.8").slow, Limit { on: true, value: dragged as u32 });
}

#[test]
fn clicking_an_event_opens_its_moment() {
    let mut window = sample_window();
    window.click("Cảnh báo");
    let rows = journal(&window);
    window.click(&rows[4]);
    window.wait_for("Về hiện tại");
    // Khoảng 10 phút quanh lúc đó có 95 giây mất hẳn, trong khi bình thường chỉ mất 6%.
    let loss = |label: &str| label.split_once("mất gói ")?.1.split_once('%')?.0.replace(',', ".").parse::<f32>().ok();
    let graph = |h: &Harness<App>| h.query_by_label_contains("Đồ thị hop 7").and_then(|node| loss(&node.accesskit_node().label()?));
    window.wait("đồ thị của lúc mất kết nối", |h| graph(h) > Some(14.0));

    window.click("Cảnh báo");
    window.click(&rows[3]);
    window.wait_for("Tới đích nhanh hơn");
    window.assert_shown("Khác ở hop 3–4, ngắn hơn 1 hop");
}

#[test]
fn alert_page_opens_without_targets() {
    let mut window = open(Theme::Light, [1000.0, 700.0], |_, _| ());
    window.click("Cảnh báo");
    assert_eq!(window.count("Theo dõi 8.8.8.8"), 0);
    window.assert_shown("Chưa có sự việc nào");
}

const SECRET: &str = "4839574812:AAHdqTcvCH1vGWJxfSeofSAs0K5PALDsaw";

/// Đã nối bot của dịch vụ này từ lần chạy trước.
fn link(dir: &Path, service: Service) {
    let path = dir.join(book::FILE);
    let mut book = Book::load(&path).unwrap();
    let contact = Contact { chat: "77".into(), name: "Lan Trần".into() };
    let account = Account { on: true, token: Token::find(SECRET).unwrap(), bot: "baomang_bot".into(), contact };
    book.set_account(service, Some(account));
    book.save(&path).unwrap();
}

fn linked_window(service: Service) -> Window {
    let dir = tempfile::tempdir().unwrap();
    sample(&mut Store::open(&dir.path().join("history.db")).unwrap(), now_ms());
    link(dir.path(), service);
    let mut window = open_in(dir, Theme::Light, [1280.0, 800.0]);
    window.click("Cảnh báo");
    window
}

fn saved_book(window: &Window) -> Book {
    Book::load(&window.dir.path().join(book::FILE)).unwrap()
}

/// Thay cả ô đang gõ bằng đoạn này.
fn paste(window: &mut Window, field: &str, text: &str) {
    window.click(field);
    window.harness.key_press_modifiers(Modifiers::COMMAND, Key::A);
    window.harness.event(egui::Event::Paste(text.into()));
    window.harness.run_steps(2);
}

#[test]
fn bot_can_be_connected() {
    let mut window = sample_window();
    window.click("Cảnh báo");
    window.assert_shown("Hiện ở góc màn hình");
    assert_eq!(toggled(&window, "Hiện thông báo trên màn hình này"), Some(Toggled::True));
    window.click("Nối Telegram");
    let can_go_on = |window: &Window| !window.harness.get_by_label("Tiếp").accesskit_node().is_disabled();
    assert!(!can_go_on(&window), "chưa dán gì");
    paste(&mut window, "Mã của bot", "xin chào");
    window.click("Tiếp");
    window.wait_for("Không thấy mã nào trong đoạn vừa dán.");
    let left = |text: &str| window.harness.get_by_label_contains(text).rect().left();
    assert!(left("Không thấy mã nào") > left("Mã được cất ở tệp riêng") + 3.0, "dòng sau đè lên vạch đỏ");
    paste(&mut window, "Mã của bot", &format!("Use this token to access the HTTP API:\n{SECRET}\nKeep it safe"));
    window.harness.key_press(Key::Enter);
    window.wait_for("Gửi cho Trực mạng");
    window.assert_shown("Đã tìm thấy @baomang_bot.");
    assert_eq!(saved_book(&window), Book::default(), "chưa chọn người nhận thì chưa nối");

    window.mail.fail(Failure::Refused("nội dung bị cấm".into()));
    window.click("Gửi cho Lan Trần");
    window.wait_for("Chưa gửi được lời chào: nội dung bị cấm");
    window.mail.fail(None);
    window.click("Gửi cho Lan Trần");
    window.wait_for("Đã nối. Mở Telegram để xem lời chào mà @baomang_bot vừa gửi.");
    window.click("Xong");
    assert_eq!((window.count("Đã nối."), window.count("Nối Telegram")), (0, 0));
    window.assert_shown("Gửi cho Lan Trần qua @baomang_bot, tin gần nhất lúc ");
    assert_eq!(toggled(&window, "Gửi cảnh báo qua Telegram"), Some(Toggled::True));
    assert!(saved_book(&window).is_on(Channel::Bot(Service::Telegram)));
}

#[test]
fn connecting_can_be_given_up() {
    let mut window = sample_window();
    window.click("Cảnh báo");
    for escape in [false, true] {
        window.click("Nối Zalo");
        paste(&mut window, "Mã của bot", SECRET);
        window.click("Tiếp");
        window.wait_for("Gửi cho Lan Trần");
        // Quay lại từ ứng dụng khác thường là bấm vào chỗ trống của cửa sổ này.
        let empty = egui::pos2(5.0, 5.0);
        window.harness.drag_at(empty);
        window.harness.drop_at(empty);
        window.harness.run_steps(3);
        window.assert_shown("Gửi cho Lan Trần");
        if escape {
            window.harness.key_press(Key::Escape)
        } else {
            window.harness.get_by_label("Thôi").click()
        }
        window.harness.run_steps(3);
        assert_eq!(window.count("Gửi cho Lan Trần"), 0);
    }
    window.click("Nối Telegram");
    window.assert_shown("Chép mã đó");
    assert_eq!(saved_book(&window), Book::default());
}

#[test]
fn recipients_can_be_switched_off_and_unlinked() {
    let mut window = linked_window(Service::Zalo);
    let (screen, zalo) = ("Hiện thông báo trên màn hình này", "Gửi cảnh báo qua Zalo");
    window.click(screen);
    window.click(zalo);
    assert_eq!((toggled(&window, screen), toggled(&window, zalo)), (Some(Toggled::False), Some(Toggled::False)));
    window.wait_for("Gửi cho Lan Trần qua baomang_bot, đang tắt");
    window.click(zalo);
    window.wait("đang tắt thì hết", |h| h.query_all_by_label_contains("baomang_bot, đang tắt").next().is_none());
    assert_eq!(toggled(&window, zalo), Some(Toggled::True));

    window.click("Ngắt Zalo");
    window.assert_shown("Lan Trần sẽ không nhận được cảnh báo nữa");
    window.click("Giữ lại");
    window.assert_shown("Gửi cho Lan Trần");
    window.click("Ngắt Zalo");
    window.click("Ngắt hẳn");
    window.wait_for("Nối Zalo");
    let book = saved_book(&window);
    assert_eq!((book.is_on(Channel::Desktop), book.account(Service::Zalo)), (false, None));
}

#[test]
fn broken_bot_says_why_and_can_be_connected_again() {
    let mut window = linked_window(Service::Zalo);
    window.click("Gửi thử qua Zalo");
    window.wait_for("baomang_bot, tin gần nhất lúc ");
    assert_eq!(window.count("Nối lại Zalo"), 0);
    window.mail.fail(Failure::Stuck("mã của bot không đúng hoặc đã bị thay".into()));
    window.click("Gửi thử qua Zalo");
    window.wait_for("Chưa gửi được: mã của bot không đúng hoặc đã bị thay.");
    window.mail.fail(None);
    window.click("Nối lại Zalo");
    paste(&mut window, "Mã của bot", SECRET);
    window.click("Tiếp");
    window.wait_for("Gửi cho Trực mạng");
    window.click("Gửi cho Trực mạng");
    window.wait_for("Đã nối.");
    window.click("Xong");
    window.assert_shown("Gửi cho Trực mạng qua baomang_bot");
    assert_eq!(window.count("Nối lại Zalo"), 0);
    window.click("Hiện thử một thông báo");
    window.wait_for("Hiện ở góc màn hình, tin gần nhất lúc ");
}

/// Mở ô thêm cổng của một đích và gõ `number`. Con trỏ phải nằm sẵn trong ô.
fn type_port(window: &mut Window, host: &str, number: &str) {
    window.click(&format!("Thêm cổng cho {host}"));
    window.harness.event(egui::Event::Text(number.into()));
    window.harness.run_steps(2);
}

#[test]
fn every_rule_can_be_reached_in_the_smallest_window() {
    let mut window = open(Theme::Light, [900.0, 600.0], |store, now| {
        sample(store, now);
        add_mail_server(store, now);
    });
    window.click("Cảnh báo");
    for host in ["bao-dien-tu.vn", "192.0.2.8", "vpn.van-phong.vn", "mail.van-phong.vn"] {
        window.click(&format!("Thêm cổng cho {host}"));
        assert_eq!(window.count("Số cổng"), 1, "{host}");
        window.harness.key_press(Key::Escape);
        window.harness.run_steps(2);
    }
}

#[test]
fn ports_can_be_added_and_removed() {
    let mut window = sample_window();
    window.click("Cảnh báo");
    type_port(&mut window, "192.0.2.8", "443");
    window.harness.key_press(Key::Enter);
    window.wait_for("Cổng TCP 443 của 192.0.2.8: nối được sau 12,3 ms");
    assert_eq!(window.count("Số cổng"), 0, "xong thì đóng lại");
    type_port(&mut window, "192.0.2.8", "53");
    window.click("UDP");
    window.click("Canh cổng này");
    window.wait_for("Cổng UDP 53 của 192.0.2.8: im lặng, không rõ có chạy không");
    window.assert_shown("Cổng TCP 443 của 192.0.2.8");

    window.harness.get_by_label_contains("192.0.2.8, Ổn định").click();
    window.wait_for("Cổng đang canh: TCP 443 nối được sau 12,3 ms; UDP 53 im lặng, không rõ có chạy không");
    window.click("Cảnh báo");
    window.click("Thôi canh TCP 443 của 192.0.2.8");
    window.wait("cổng biến mất", |h| h.query_all_by_label_contains("TCP 443").next().is_none());
    window.assert_shown("Cổng UDP 53 của 192.0.2.8");
}

#[test]
fn wrong_port_number_is_refused() {
    let mut window = sample_window();
    window.click("Cảnh báo");
    type_port(&mut window, "192.0.2.8", "70000");
    window.click("Canh cổng này");
    window.assert_shown("Số cổng từ 1 tới 65535");
    retype(&mut window, "Số cổng", "0");
    assert_eq!(window.count("Số cổng từ"), 0, "sửa lại thì lời báo cũ biến mất");
    window.click("Canh cổng này");
    window.assert_shown("Số cổng từ 1 tới 65535");
    retype(&mut window, "Số cổng", "80");
    window.click("Canh cổng này");
    window.wait_for("Cổng TCP 80 của 192.0.2.8");
    type_port(&mut window, "192.0.2.8", "80");
    window.click("Canh cổng này");
    window.assert_shown("Đang canh TCP 80 rồi");
}

#[test]
fn choosing_another_target_switches_everything() {
    let mut window = sample_window();
    window.harness.get_by_label_contains("192.0.2.8, ").click();
    window.harness.run_steps(3);
    window.assert_shown("Hop 4, 192.0.2.8");
    window.assert_shown("Chưa thấy đổi đường");
    assert_eq!(window.count("Hop 5,"), 0);
}

#[test]
fn bad_host_shows_a_message() {
    let mut window = sample_window();
    window.harness.get_by_label("Tên miền hoặc địa chỉ IP").focus();
    window.harness.get_by_label("Tên miền hoặc địa chỉ IP").type_text("hai từ");
    window.harness.run_steps(2);
    window.click("Thêm");
    window.wait_for("không phải tên miền");
}

#[test]
fn removing_a_target_asks_first() {
    let mut window = sample_window();
    window.click("Xoá");
    window.assert_shown("3 lần đổi đường");
    window.click("Giữ lại");
    assert_eq!(window.count("Giữ lại"), 0);
    window.click("Xoá");
    window.click("Xoá hẳn");
    window.wait("đích biến mất", |h| h.query_all_by_label_contains("bao-dien-tu.vn").next().is_none());
    window.assert_shown("Hop 4, 192.0.2.8");
    assert_eq!(Store::open(&window.dir.path().join("history.db")).unwrap().targets().unwrap().len(), 2);
}

/// DNS trả lời đúng lúc đang hỏi "Xoá …?" thì trang chuyển sang đích vừa thêm, và câu hỏi không được chuyển theo.
#[test]
fn removal_question_does_not_move_to_another_target() {
    let dir = tempfile::tempdir().unwrap();
    sample(&mut Store::open(&dir.path().join("history.db")).unwrap(), now_ms());
    let network = Quiet::default();
    let silence = network.silence.clone();
    let held = silence.lock().unwrap();
    let mut window = open_on(network, dir, Theme::Light, [1280.0, 800.0]);
    window.wait_for("Hop 7, 192.0.2.80");
    window.harness.get_by_label("Tên miền hoặc địa chỉ IP").focus();
    window.harness.get_by_label("Tên miền hoặc địa chỉ IP").type_text("moi-them.vn");
    window.harness.run_steps(2);
    window.click("Thêm");
    window.click("Xoá");
    window.assert_shown("Xoá bao-dien-tu.vn?");
    drop(held);
    window.wait_for("moi-them.vn, ");
    assert_eq!(window.count("Xoá hẳn"), 0);
}

#[test]
fn one_name_is_added_over_both_families() {
    let mut window = open(Theme::Light, [1000.0, 700.0], |_, _| ());
    window.harness.run_steps(2);
    window.click("Cả hai");
    paste(&mut window, "Tên miền hoặc địa chỉ IP", "hai-loai.vn");
    window.click("Thêm");
    window.wait_for("hai-loai.vn (IPv6), ");
    window.assert_shown("hai-loai.vn, ");
    window.assert_shown("2001:db8::90");
}

/// Một tên máy theo dõi qua cả hai loại địa chỉ, với địa chỉ IPv6 dài như ngoài đời.
fn dual_sample(store: &mut Store, now: Millis) {
    let leg = |from, path, steps| Leg { from, path, steps, loss: 1, down: 0..0 };
    let four = leg(now - 2 * HOUR, "192.168.1.1 10.20.0.1 203.0.113.9 192.0.2.80", &[0.6, 1.8, 2.1, 1.4]);
    add_target(store, "bao-dien-tu.vn", "192.0.2.80", &[four], now);
    let old = "2001:db8:623e:3be4::1 2001:db8:0:117::21 2001:db8:ffff:ffff:120:72:0:241 * 2001:db8:4860:4860::8888";
    let new = "2001:db8:623e:3be4::1 2001:db8:0:117::21 2001:db8:ffff:ffff:27:68:250:14 2001:db8:1:97::9 2001:db8:4860:4860::8888";
    let legs = [leg(now - 2 * HOUR, old, &[0.6, 1.9, 2.4, 0.0, 1.2]), leg(now - 30 * MINUTE, new, &[0.6, 1.9, 9.4, 2.0, 1.2])];
    add_target(store, "bao-dien-tu.vn", "2001:db8:4860:4860::8888", &legs, now);
}

#[test]
fn empty_state_says_what_to_do() {
    let mut window = open(Theme::Light, [1000.0, 700.0], |_, _| ());
    window.harness.run_steps(2);
    window.assert_shown("Chưa theo dõi đích nào");
    window.click("Theo dõi 8.8.8.8");
    window.wait_for("Đang đo vòng đầu tiên");
    window.assert_shown("8.8.8.8");
}

#[test]
fn small_window_still_shows_the_essentials() {
    let mut window = open(Theme::Dark, [900.0, 600.0], sample);
    window.wait_for("Hop 7, 192.0.2.80");
    window.assert_shown("Đồ thị hop 7");
    window.assert_shown("Khác ở hop 3–4, dài hơn 1 hop");
    let assert_fits = |window: &Window, text: &str| {
        let right = window.harness.get_by_label_contains(text).rect().right();
        assert!(right <= 892.0, "“{text}” tràn ra ngoài cửa sổ, tới {right}");
    };
    assert_fits(&window, "Số liệu tính từ");
    let (strip, floor) =
        (window.harness.get_by_label_contains("Đồ thị hop 7").rect(), window.harness.get_by_label("So sánh hai thời điểm").rect().top());
    // Dưới dải là trục thời gian cao 20, rồi hai lề 12 và 10.
    assert!(strip.bottom() + 42.0 <= floor + 0.5, "phải thấy trọn một dải và trục thời gian: {strip:?}, khu so sánh từ {floor}");
    window.click("24 giờ");
    window.click("‹");
    window.wait_for("Về hiện tại");
    assert_fits(&window, "Về hiện tại");
}

/// Đích chưa đổi đường lần nào thì nút so sánh đứng sau một câu dài.
#[test]
fn small_window_shows_the_whole_comparison_button() {
    let mut window = open(Theme::Light, [900.0, 600.0], sample);
    window.harness.get_by_label_contains("192.0.2.8, Ổn định").click();
    window.harness.run_steps(3);
    window.assert_shown("Chưa thấy đổi đường từ");
    let button = window.harness.get_by_label("So sánh hai thời điểm").rect();
    assert!(button.right() <= 892.0 && button.bottom() <= 592.0, "nút bị cắt: {button:?}");
}

#[test]
fn export_offers_the_open_graphs() {
    let mut window = sample_window();
    window.harness.get_by_label_contains("Hop 2, 10.20.0.1").click();
    window.wait_for("Đồ thị hop 2");
    window.click("Xuất báo cáo");
    window.wait_for("Xem trước: ");
    window.assert_shown(": bao-dien-tu.vn, hop 2; bao-dien-tu.vn, hop 7, đích");
    window.click("Ngày");
    let day = |at| report::title(&Unit::Day.around(at));
    window.wait_for(&format!("Xem trước: {}: ", day(now_ms())));
    window.click("Khoảng liền trước");
    window.wait_for(&format!("Xem trước: {}: ", day(now_ms() - 24 * HOUR)));
    window.click("Đóng");
    assert_eq!(window.count("Lưu CSV"), 0);

    window.click("So sánh đồ thị");
    window.click("Xuất báo cáo");
    window.wait_for(": bao-dien-tu.vn, hop 7, đích; 192.0.2.8, hop 4, đích; vpn.van-phong.vn, hop 3, đích");
}

#[test]
fn export_cannot_go_into_the_future() {
    let mut window = sample_window();
    window.click("Xuất báo cáo");
    let is_last = |window: &Window| window.harness.get_by_label("Khoảng liền sau").accesskit_node().is_disabled();
    assert!(is_last(&window), "khoảng đang xem kéo tới hiện tại");
    window.click("Tháng");
    assert!(is_last(&window), "tháng sau chưa tới");
    window.click("Khoảng liền trước");
    assert!(!is_last(&window));
}

/// Không có card đồ hoạ thì không dựng được hình, nhưng vẫn lưu được số đo và báo cáo.
#[test]
fn report_and_numbers_are_saved_without_a_graphics_card() {
    let mut window = sample_window();
    window.click("So sánh đồ thị");
    window.click("Xuất báo cáo");
    window.click("Lưu HTML");
    window.wait_for("Đã lưu Báo cáo 3 đích ");
    window.click("Lưu CSV");
    window.wait_for("Đã lưu 3 tệp");
    let files: Vec<PathBuf> = window.dir.path().join("Ảnh").read_dir().unwrap().map(|file| file.unwrap().path()).collect();
    let read = |start: &str, ending: &str| {
        let is_wanted = |path: &&PathBuf| {
            let name = path.file_name().unwrap().to_str().unwrap();
            name.starts_with(start) && name.ends_with(ending)
        };
        std::fs::read_to_string(files.iter().find(is_wanted).unwrap_or_else(|| panic!("không có {start}…{ending}: {files:?}"))).unwrap()
    };
    let page = read("Báo cáo 3 đích ", ".html");
    for text in ["<h2>bao-dien-tu.vn</h2>", "<h2>vpn.van-phong.vn</h2>", "Đổi đường 1 lần", "core1.nhamang-b.vn", "Đích không trả lời ping"]
    {
        assert!(page.contains(text), "báo cáo thiếu “{text}”");
    }
    let numbers = read("bao-dien-tu.vn ", ".csv");
    let is_whole = |host: &str| numbers.lines().skip(1).all(|line| line.split(',').count() == 9 && line.split(',').nth(1) == Some(host));
    assert!(is_whole("bao-dien-tu.vn") && numbers.lines().count() > 1000);
    assert!(numbers.contains(",3,198.51.100.13,") && numbers.contains(",dich,192.0.2.80,"));
}

/// Bề rộng, chiều cao và màu của từng điểm.
fn read_png(path: &Path) -> (u32, u32, Vec<[u8; 3]>) {
    let mut reader = png::Decoder::new(BufReader::new(File::open(path).unwrap())).read_info().unwrap();
    let mut bytes = vec![0; reader.output_buffer_size().unwrap()];
    let frame = reader.next_frame(&mut bytes).unwrap();
    (frame.width, frame.height, bytes.as_chunks::<3>().0.to_vec())
}

fn studio_window(theme: Theme) -> Window {
    let dir = tempfile::tempdir().unwrap();
    sample(&mut Store::open(&dir.path().join("history.db")).unwrap(), now_ms());
    open_with(dir, theme, [1280.0, 800.0])
}

/// Đợi hình xem trước, bấm lưu, và trả về tệp vừa có thêm trong thư mục ảnh.
fn save_picture(window: &mut Window) -> PathBuf {
    let folder = window.dir.path().join("Ảnh");
    let files = || folder.read_dir().map_or(Vec::new(), |files| files.map(|file| file.unwrap().path()).collect());
    let before = files();
    let ready = |h: &Harness<App>| h.query_by_label("Lưu hình").is_some_and(|button| !button.accesskit_node().is_disabled());
    window.wait("hình xem trước", ready);
    window.click("Lưu hình");
    window.wait_for("Đã lưu ");
    files().into_iter().find(|file| !before.contains(file)).expect("có tệp mới")
}

/// Hình thật, dựng bằng CPU như trong chương trình.
#[test]
fn exported_picture_is_saved() {
    let mut window = studio_window(Theme::Dark);
    window.wait_for("Hop 7, 192.0.2.80");
    window.click("Xuất báo cáo");
    window.click("Ngày");
    let close = |window: &Window| window.harness.get_by_label("Đóng").rect();
    let before = close(&window);
    let path = save_picture(&mut window);
    assert_eq!(close(&window), before, "hàng nút không nhích đi trong lúc dựng hình");
    assert_eq!(
        path.file_name().unwrap().to_str().unwrap(),
        format!("bao-dien-tu.vn {}.png", report::file_name(&Unit::Day.around(now_ms())))
    );
    let (width, height, pixels) = read_png(&path);
    assert_eq!(width, 2400);
    assert!((900..2000).contains(&height), "cao {height}");
    assert_eq!(pixels[0], [255; 3], "nền trắng dù cửa sổ đang ở nền tối");
    for (color, what) in [([0x25, 0x7d, 0xe0], "độ trễ"), ([0xdc, 0x3c, 0x3d], "mất gói"), ([0xe0, 0x96, 0x00], "đổi đường")]
    {
        let found = pixels.iter().filter(|pixel| pixel.iter().zip(color).all(|(a, b)| a.abs_diff(b) <= 3)).count();
        assert!(found > 100, "hình thiếu màu của {what}: {found} điểm");
    }
}

/// Đi qua mọi trang và mọi hộp thoại bằng tiếng Anh, tới đâu thì gọi `visit` với tên của chỗ đó.
fn english_tour(visit: &mut dyn FnMut(&mut Window, &str)) {
    let mut window = open(Theme::Light, [1280.0, 860.0], sample);
    window.wait_for("The target is ");
    window.wait_for("core1.nhamang-b.vn");
    visit(&mut window, "chinh");
    window.harness.hover_at(window.harness.get_by_label_contains("Graph of hop 7").rect().center() + Vec2::new(200.0, 0.0));
    visit(&mut window, "re-do-thi");
    window.harness.hover_at(window.harness.get_by_label_contains("Hop 7, ").rect().center());
    window.harness.run_steps(8);
    visit(&mut window, "re-hop");
    window.click("6 hours");
    window.wait_for("Hop 3, ");
    window.harness.get_by_label_contains("Hop 3, ").click();
    window.wait_for("Graph of hop 3");
    window.click("Showing hop 3");
    visit(&mut window, "doi-hop");
    window.harness.key_press(Key::Escape);
    window.click("Compare two moments");
    window.wait_for("Point A");
    std::thread::sleep(Duration::from_millis(300));
    visit(&mut window, "hai-thoi-diem");
    window.click("Custom");
    paste(&mut window, "From time", "last week");
    window.click("View this period");
    window.assert_shown("“last week” was not understood");
    visit(&mut window, "loi-khoang");
    window.harness.key_press(Key::Escape);
    window.harness.run_steps(2);
    window.click("Remove");
    visit(&mut window, "xoa");
    window.click("Keep");
    window.click("Export report");
    window.wait("hình xem trước", |h| h.query_by_label("Save image").is_some_and(|button| !button.accesskit_node().is_disabled()));
    visit(&mut window, "xuat");
    window.click("Save image");
    window.wait_for("Saved bao-dien-tu.vn");
    visit(&mut window, "da-luu");
    window.click("Close");
    window.click("Compare graphs");
    std::thread::sleep(Duration::from_millis(300));
    visit(&mut window, "so-sanh-3");
    window.click("5 graphs");
    std::thread::sleep(Duration::from_millis(300));
    visit(&mut window, "so-sanh");
    window.click("Overview");
    visit(&mut window, "tong-quan");
    window.click("More actions for 192.0.2.8");
    visit(&mut window, "tong-quan-them");
    window.harness.key_press(Key::Escape);
    window.click("Two-row mode");
    visit(&mut window, "tong-quan-2-dong");
    window.click("Exit two-row mode");
    window.click("Alerts");
    window.click("Add a port for 192.0.2.8");
    window.harness.event(egui::Event::Text("70000".into()));
    window.harness.run_steps(2);
    window.click("Watch this port");
    visit(&mut window, "canh-bao-cong");
    window.harness.key_press(Key::Escape);
    window.harness.run_steps(2);
    window.click("Connect Zalo");
    paste(&mut window, "Bot token", SECRET);
    window.click("Next");
    window.wait_for("Send to Trực mạng");
    visit(&mut window, "noi-bot");
    window.click("Send to Trực mạng");
    window.wait_for("Connected.");
    window.click("Done");
    window.click("Disconnect Zalo");
    visit(&mut window, "ngat-bot");
    window.click("Keep");
    window.harness.hover_at(window.harness.get_by_label("Log").rect().center());
    visit(&mut window, "canh-bao");

    let mut window = open(Theme::Dark, [900.0, 600.0], sample);
    window.wait_for("The target is ");
    visit(&mut window, "nho-chinh");
    window.click("Compare graphs");
    visit(&mut window, "nho-so-sanh");
    window.click("Overview");
    visit(&mut window, "nho-tong-quan");
    window.click("Alerts");
    visit(&mut window, "nho-canh-bao");
    window.click("Connect Telegram");
    visit(&mut window, "nho-noi-bot");
    let mut window = open(Theme::Light, [900.0, 600.0], |_, _| ());
    visit(&mut window, "nho-trong");
}

/// Mọi chữ đang được vẽ, và mọi lời dành cho trình đọc màn hình.
fn everything_written(window: &Window) -> Vec<String> {
    fn drawn(shape: &Shape, told: &mut Vec<String>) {
        match shape {
            Shape::Text(text) => told.push(text.galley.text().to_owned()),
            Shape::Vec(shapes) => shapes.iter().for_each(|shape| drawn(shape, told)),
            _ => {}
        }
    }
    let mut told = Vec::new();
    window.harness.output().shapes.iter().for_each(|shape| drawn(&shape.shape, &mut told));
    for node in window.harness.root().children_recursive() {
        let node = node.accesskit_node();
        told.extend(node.label().into_iter().chain(node.value()));
    }
    told
}

#[test]
fn nothing_is_left_untranslated() {
    /// Tên của người và bot trong dữ liệu mẫu, thư mục của test, tên tiếng Việt trên nút đổi tiếng, và nút trong Zalo.
    const NAMES: [&str; 6] = ["Lan Trần", "Trực mạng", "Ảnh", "Tiếng Việt", "Tạo bot", "–"];
    /// Những từ tiếng Việt không có dấu mà chương trình có dùng.
    const BARE: [&str; 8] = ["Nay", "TB", "Cao", "Xong", "sau", "Hai", "Ba", "THẤP"];
    with_lang(Lang::En, || {
        let mut pages = 0;
        english_tour(&mut |window, page| {
            window.harness.run_steps(3);
            let told = everything_written(window);
            assert!(told.len() > 10, "{page}: phải đọc được chữ trên cửa sổ");
            for text in told {
                let rest = NAMES.iter().fold(text.clone(), |text, name| text.replace(name, ""));
                assert!(!rest.chars().any(|letter| letter.is_alphabetic() && !letter.is_ascii()), "{page}: còn sót “{text}”");
                assert!(!rest.split(|letter: char| !letter.is_alphanumeric()).any(|word| BARE.contains(&word)), "{page}: còn sót “{text}”");
            }
            pages += 1;
        });
        assert!(pages > 20);
    });
}

/// Đổi được ngay, và lần mở sau vẫn nhớ.
#[test]
fn language_is_switched_at_once_and_remembered() {
    with_lang(Lang::Vi, || {
        let mut window = sample_window();
        window.assert_shown("Tổng quan");
        window.click("English");
        window.assert_shown("Overview");
        assert_eq!(window.count("Tổng quan"), 0);
        assert_eq!(Lang::saved(window.dir.path()), Some(Lang::En));
        window.click("Tiếng Việt");
        window.assert_shown("Tổng quan");
        assert_eq!(Lang::saved(window.dir.path()), Some(Lang::Vi));
    });
}

/// Cửa sổ tiếng Việt vẫn xuất được báo cáo tiếng Anh.
#[test]
fn report_can_be_in_another_language() {
    let mut window = studio_window(Theme::Light);
    window.wait_for("Hop 7, 192.0.2.80");
    window.click("Xuất báo cáo");
    window.wait_for("Xem trước: ");
    window.click("Báo cáo bằng English");
    window.wait_for("hop 7, target");
    window.assert_shown("Chọn khoảng để xuất");
    window.click("Lưu HTML");
    window.wait_for(".html");
    let folder = window.dir.path().join("Ảnh");
    let page =
        folder.read_dir().unwrap().map(|file| file.unwrap().path()).find(|path| path.extension().is_some_and(|ending| ending == "html"));
    let page = std::fs::read_to_string(page.unwrap()).unwrap();
    assert!(page.contains("<html lang=\"en\">") && page.contains("Report for bao-dien-tu.vn"));
    assert!(!page.chars().any(|letter| letter.is_alphabetic() && !letter.is_ascii()), "{page}");
}

/// Ảnh của mọi trang bằng tiếng Anh: `PICTURES=thư_mục cargo test --test ui english_pictures -- --ignored`.
#[test]
#[ignore = "dựng ảnh màn hình để xem bằng mắt"]
fn english_pictures() {
    let folder = PathBuf::from(std::env::var("PICTURES").expect("đặt PICTURES là thư mục để ghi ảnh"));
    with_lang(Lang::En, || {
        english_tour(&mut |window, page| {
            window.harness.run_steps(3);
            window.harness.render().unwrap().save(folder.join(format!("en-{page}.png"))).unwrap();
            if page == "da-luu" {
                let saved = window.dir.path().join("Ảnh").read_dir().unwrap().next().unwrap().unwrap().path();
                std::fs::copy(saved, folder.join("en-hinh-xuat.png")).unwrap();
            }
        });
    });
}

/// Không kiểm tra gì, chỉ dựng ảnh để xem bằng mắt: `PICTURES=thư_mục cargo test --test ui pictures -- --ignored`.
/// Chỉ cần vài trang thì thêm `PAGES=chinh,so-sanh`.
#[test]
#[ignore = "dựng ảnh màn hình để xem bằng mắt"]
fn pictures() {
    let folder = PathBuf::from(std::env::var("PICTURES").expect("đặt PICTURES là thư mục để ghi ảnh"));
    let pages = std::env::var("PAGES").unwrap_or("chinh,tong-quan,so-sanh,nho,xuat,canh-bao,noi-bot,loi,ipv6".into());
    let save = |window: &mut Window, name: &str| {
        window.harness.run_steps(3);
        window.harness.render().unwrap().save(folder.join(name)).unwrap();
    };
    let pause = || std::thread::sleep(Duration::from_millis(300));
    for (theme, name) in [(Theme::Light, "sang"), (Theme::Dark, "toi")] {
        if pages.contains("chinh") {
            main_pictures(theme, |window, page| save(window, &format!("{name}-{page}.png")));
        }
        if pages.contains("so-sanh") {
            let mut window = open(theme, [1280.0, 860.0], sample);
            window.click("So sánh đồ thị");
            save(&mut window, &format!("{name}-so-sanh-3.png"));
            window.click("6 giờ");
            window.click("5 đồ thị");
            window.click("Đồ thị 4 vẽ đích: Chọn đích…");
            window.click("bao-dien-tu.vn 192.0.2.80");
            window.click("Đồ thị 4 vẽ hop: Hop 7, đích");
            window.click("Hop 3 198.51.100.13  core1.nhamang-b.vn");
            window.click("Vạch đổi đường của đồ thị 4");
            pause();
            window
                .harness
                .hover_at(window.harness.get_by_label_contains("Đồ thị 192.0.2.8, hop 4").rect().center() + Vec2::new(150.0, 10.0));
            save(&mut window, &format!("{name}-so-sanh-5.png"));
        }
    }
    if pages.contains("tong-quan") {
        overview_pictures(&save);
    }
    if pages.contains("noi-bot") {
        connect_pictures(&save);
    }
    if pages.contains("xuat") {
        let mut window = studio_window(Theme::Light);
        window.click("6 giờ");
        window.wait_for("Hop 3, ");
        window.harness.get_by_label_contains("Hop 3, ").click();
        window.wait_for("Đồ thị hop 3");
        window.click("Xuất báo cáo");
        std::fs::copy(save_picture(&mut window), folder.join("xuat-6-gio.png")).unwrap();
        save(&mut window, "hop-thoai-xuat.png");
        window.click("Lưu HTML");
        window.wait_for(".html");
        let is_page = |path: &PathBuf| path.extension().is_some_and(|ending| ending == "html");
        let page = window.dir.path().join("Ảnh").read_dir().unwrap().map(|file| file.unwrap().path()).find(is_page).unwrap();
        std::fs::copy(page, folder.join("xuat-6-gio.html")).unwrap();
        save(&mut window, "hop-thoai-xuat-html.png");
        window.click("Tháng");
        std::fs::copy(save_picture(&mut window), folder.join("xuat-thang.png")).unwrap();
        window.click("Đóng");
        window.click("So sánh đồ thị");
        window.click("5 đồ thị");
        window.click("6 giờ");
        window.click("Xuất báo cáo");
        std::fs::copy(save_picture(&mut window), folder.join("xuat-so-sanh.png")).unwrap();
    }
    if pages.contains("canh-bao") {
        alert_pictures(&folder);
    }
    if pages.contains("loi") {
        let mut window = open(Theme::Light, [1280.0, 800.0], sample);
        window.wait_for("Tới đích chậm hơn");
        window.click("Tuỳ chọn");
        paste(&mut window, "Từ lúc", "tuần trước");
        window.click("Xem khoảng này");
        save(&mut window, "loi-khoang.png");
        window.harness.key_press(Key::Escape);
        paste(&mut window, "Tên miền hoặc địa chỉ IP", "khong-co.example");
        window.click("Thêm");
        window.wait_for("Không tìm thấy");
        window.click("Xuất báo cáo");
        window.wait("hình xem trước", |h| h.query_by_label("Lưu hình").is_some());
        save(&mut window, "loi-xuat.png");
    }
    if pages.contains("ipv6") {
        for (size, name) in [([1280.0, 860.0], "rong"), ([900.0, 600.0], "hep")] {
            let mut window = open(Theme::Light, size, dual_sample);
            window.harness.run_steps(2);
            window.harness.get_by_label_contains("bao-dien-tu.vn (IPv6), ").click();
            window.wait_for("Hop 3, 2001:db8:ffff");
            save(&mut window, &format!("ipv6-{name}-chinh.png"));
            window.click("Tổng quan");
            save(&mut window, &format!("ipv6-{name}-tong-quan.png"));
        }
    }
    if pages.contains("nho") {
        let mut window = open(Theme::Light, [900.0, 600.0], sample);
        window.wait_for("Tới đích chậm hơn");
        save(&mut window, "nho-chinh.png");
        window.click("So sánh đồ thị");
        window.click("5 đồ thị");
        save(&mut window, "nho-so-sanh.png");
        let mut window = open(Theme::Light, [1000.0, 700.0], |_, _| ());
        save(&mut window, "nho-trong.png");
    }
}

fn overview_pictures(save: &dyn Fn(&mut Window, &str)) {
    let kinds = [(Theme::Light, [1280.0, 860.0], "sang"), (Theme::Dark, [1280.0, 860.0], "toi"), (Theme::Light, [900.0, 600.0], "nho")];
    for (theme, size, name) in kinds {
        let mut window = open(theme, size, sample);
        window.click("Tổng quan");
        save(&mut window, &format!("{name}-tong-quan.png"));
        window.click("Chế độ 2 dòng");
        save(&mut window, &format!("{name}-tong-quan-2-dong.png"));
    }
}

/// Cổng bị từ chối thì phải đợi nửa phút mới chắc là hỏng, nên các cửa sổ cùng đợi một lần.
fn connect_pictures(save: &dyn Fn(&mut Window, &str)) {
    let kinds = [(Theme::Light, [1280.0, 800.0], "sang"), (Theme::Dark, [1280.0, 800.0], "toi"), (Theme::Light, [900.0, 600.0], "nho")];
    for (theme, size, name) in kinds {
        let dir = tempfile::tempdir().unwrap();
        sample(&mut Store::open(&dir.path().join("history.db")).unwrap(), now_ms());
        link(dir.path(), Service::Telegram);
        let mut window = open_in(dir, theme, size);
        window.click("Cảnh báo");
        window.click("Nối Zalo");
        paste(&mut window, "Mã của bot", "nhầm rồi");
        window.click("Tiếp");
        window.wait_for("Không thấy mã nào");
        save(&mut window, &format!("{name}-noi-bot-1.png"));
        paste(&mut window, "Mã của bot", SECRET);
        window.click("Tiếp");
        window.wait_for("Gửi cho Trực mạng");
        save(&mut window, &format!("{name}-noi-bot-2.png"));
        window.click("Gửi cho Trực mạng");
        window.wait_for("Đã nối.");
        save(&mut window, &format!("{name}-noi-bot-3.png"));
        window.click("Xong");
        let reason = "không kết nối được tới máy chủ của Telegram. Nhiều nhà mạng ở Việt Nam chặn Telegram";
        window.mail.fail(Failure::Later { reason: reason.into(), after: None });
        window.click("Gửi thử qua Telegram");
        window.wait_for("Chưa gửi được");
        save(&mut window, &format!("{name}-noi-bot-4.png"));
        window.mail.fail(Failure::Stuck("người nhận không cho bot này nhắn nữa".into()));
        window.click("Gửi thử qua Telegram");
        window.wait_for("không cho bot này nhắn");
        window.click("Ngắt Zalo");
        save(&mut window, &format!("{name}-noi-bot-5.png"));
        window.click("Giữ lại");
        window.click("Nối lại Telegram");
        save(&mut window, &format!("{name}-noi-bot-6.png"));
        paste(&mut window, "Mã của bot", SECRET);
        window.click("Tiếp");
        window.wait_for("Gửi cho Trực mạng");
        save(&mut window, &format!("{name}-noi-bot-7.png"));
    }
}

fn alert_pictures(folder: &Path) {
    let kinds = [(Theme::Light, [1280.0, 800.0], "sang"), (Theme::Dark, [1280.0, 800.0], "toi"), (Theme::Light, [900.0, 600.0], "nho")];
    let mut windows = kinds.map(|(theme, size, name)| {
        let dir = tempfile::tempdir().unwrap();
        let mut store = Store::open(&dir.path().join("history.db")).unwrap();
        let now = now_ms();
        sample(&mut store, now);
        add_mail_server(&mut store, now);
        drop(store);
        let mut window = open_on(Quiet { broken: Some(MAIL), ..Quiet::default() }, dir, theme, size);
        window.wait_for("Cảnh báo, 1 việc");
        window.harness.get_by_label_contains("Cảnh báo, 1 việc").click();
        window.harness.run_steps(3);
        for (host, is_udp, number) in
            [("vpn.van-phong.vn", false, "443"), ("192.0.2.8", true, "53"), ("192.0.2.8", false, "443"), ("bao-dien-tu.vn", false, "25")]
        {
            type_port(&mut window, host, number);
            window.click(if is_udp { "UDP" } else { "TCP" });
            window.click("Canh cổng này");
        }
        window.click("Báo khi bao-dien-tu.vn độ trễ quá mức");
        (window, name)
    });
    std::thread::sleep(Duration::from_secs(31));
    for (window, name) in &mut windows {
        let save = |window: &mut Window, page: &str| {
            window.harness.run_steps(3);
            window.harness.render().unwrap().save(folder.join(format!("{name}-canh-bao{page}.png"))).unwrap();
        };
        window.wait_for("Cảnh báo, 2 việc");
        let row = window.harness.query_all_by_label_contains("Mất kết nối, 192.0.2.8").next().unwrap().rect().center();
        window.harness.hover_at(row);
        save(window, "");
        type_port(window, "bao-dien-tu.vn", "70000");
        window.click("Canh cổng này");
        save(window, "-them-cong");
        window.harness.key_press(Key::Escape);
        window.harness.run_steps(2);
        window.harness.get_by_label_contains("Cổng TCP 25 bị từ chối, bao-dien-tu.vn").click();
        window.wait_for("Tới đích chậm hơn");
        window.click("Tuỳ chọn");
        save(window, "-dich");
    }
}

fn main_pictures(theme: Theme, save: impl Fn(&mut Window, &str)) {
    let mut window = open(theme, [1280.0, 800.0], sample);
    window.wait_for("Tới đích chậm hơn");
    window.wait_for("core1.nhamang-b.vn");
    save(&mut window, "chinh");
    window.harness.hover_at(window.harness.get_by_label_contains("Đồ thị hop 7").rect().center() + Vec2::new(200.0, 0.0));
    save(&mut window, "re-do-thi");
    window.harness.hover_at(window.harness.get_by_label_contains("Hop 7, ").rect().center());
    window.harness.run_steps(8);
    save(&mut window, "re-hop");
    window.click("6 giờ");
    window.wait_for("Hop 3, ");
    window.harness.get_by_label_contains("Hop 3, ").click();
    window.wait_for("Đồ thị hop 3");
    std::thread::sleep(Duration::from_millis(300));
    window.click("Vạch đổi đường của hop 3");
    window.click("Đang vẽ hop 3");
    save(&mut window, "doi-hop");
    window.harness.key_press(Key::Escape);
    window.click("So sánh hai thời điểm");
    window.wait_for("Mốc A");
    std::thread::sleep(Duration::from_millis(300));
    save(&mut window, "hai-thoi-diem");
}

fn overview_window(size: [f32; 2]) -> Window {
    let mut window = open(Theme::Light, size, sample);
    window.click("Tổng quan");
    window
}

/// Số hop có dấu đổi đường trên các thẻ.
fn marks(window: &Window) -> usize {
    let rows = window.harness.query_all_by_label_contains(": Hop ");
    rows.filter(|row| row.accesskit_node().label().is_some_and(|label| label.ends_with("lần đổi"))).count()
}

#[test]
fn overview_sums_up_every_target() {
    let window = overview_window([1280.0, 860.0]);
    window.assert_shown("Thẻ 192.0.2.8, Tốt");
    window.assert_shown("Thẻ vpn.van-phong.vn, Không phản hồi");
    window.assert_shown("Thẻ bao-dien-tu.vn, ");
    window.assert_shown("bao-dien-tu.vn: Hop 3, 198.51.100.13, mất gói 0%, 3 lần đổi");
    window.assert_shown("bao-dien-tu.vn: Hop 4, 198.51.100.77, mất gói 0%, 2 lần đổi");
    window.assert_shown("vpn.van-phong.vn: Đích, 192.0.2.200, mất gói 100%");
    assert_eq!(marks(&window), 2, "hop bị đẩy lùi hay không đổi thì không có dấu");
    let row = |label: &str| window.harness.get_by_label_contains(label).rect();
    let [first, second, third] = ["Thẻ bao-dien-tu.vn", "Thẻ 192.0.2.8", "Thẻ vpn.van-phong.vn"].map(row);
    assert!(first.top() == second.top() && second.left() > first.right() && third.top() > first.bottom(), "hai cột");
}

#[test]
fn clicking_a_hop_on_a_card_draws_that_hop() {
    let mut window = overview_window([1280.0, 860.0]);
    window.assert_shown("Đồ thị cột của bao-dien-tu.vn, Hop 7, đích");
    for chart in ["Đồ thị cột của bao-dien-tu.vn, Hop 3", "Đồ thị cột của bao-dien-tu.vn, Hop 7, đích"] {
        window.harness.get_by_label_contains("bao-dien-tu.vn: Hop 3").click();
        window.harness.run_steps(3);
        window.assert_shown(chart);
        window.assert_shown("Đồ thị cột của 192.0.2.8, Hop 4, đích");
    }
}

#[test]
fn route_marks_can_be_hidden_alone_or_reset() {
    let mut window = overview_window([1280.0, 860.0]);
    let choose = |window: &mut Window, from: &str, to: &str| {
        window.click(&format!("Đổi đường: {from}"));
        window.click(to);
    };
    assert_eq!(marks(&window), 2);
    let listed = |window: &Window| window.count("bao-dien-tu.vn: đổi đường");
    assert_eq!(listed(&window), 3);
    choose(&mut window, "Đánh dấu hop đã đổi", "Chỉ hop đã đổi");
    assert_eq!((window.count("bao-dien-tu.vn: Hop"), window.count("bao-dien-tu.vn: Đích")), (2, 1));
    choose(&mut window, "Chỉ hop đã đổi", "Ẩn thay đổi");
    assert_eq!((window.count("bao-dien-tu.vn: Hop"), marks(&window), listed(&window)), (6, 0, 0));
    choose(&mut window, "Ẩn thay đổi", "Đánh dấu hop đã đổi");
    window.click("Đặt lại dấu");
    assert_eq!((window.count("bao-dien-tu.vn: Hop"), marks(&window), listed(&window)), (6, 0, 0));
    // Lịch sử vẫn còn.
    window.click("Mở bao-dien-tu.vn");
    window.wait_for("Tới đích chậm hơn");
}

#[test]
fn cards_lead_to_the_page_of_the_target() {
    let mut window = overview_window([1280.0, 860.0]);
    window.click("Mở 192.0.2.8");
    window.assert_shown("Chưa thấy đổi đường từ");
    window.click("Tổng quan");
    window.harness.get_all_by_label_contains("bao-dien-tu.vn: đổi đường").next().unwrap().click();
    window.harness.run_steps(3);
    window.wait_for("Tới đích chậm hơn");
}

#[test]
fn card_menu_pauses_and_exports() {
    let mut window = overview_window([1280.0, 860.0]);
    window.click("Thêm việc với 192.0.2.8");
    window.click("Tạm dừng");
    window.wait_for("Thẻ 192.0.2.8, Tạm dừng");
    window.click("Thêm việc với 192.0.2.8");
    window.click("Đo tiếp");
    window.wait("đo tiếp", |h| h.query_by_label_contains("Thẻ 192.0.2.8, Tạm dừng").is_none());
    window.click("Thêm việc với 192.0.2.8");
    window.click("Xuất báo cáo");
    window.wait("hộp xuất báo cáo", |h| h.query_by_label("Lưu hình").is_some());
}

/// Chế độ 2 dòng chỉ còn các thẻ, và lần mở sau vẫn như vậy.
#[test]
fn two_row_mode_fills_the_window_and_is_remembered() {
    let mut window = overview_window([900.0, 600.0]);
    window.click("Chế độ 2 dòng");
    let check = |window: &Window| {
        assert_eq!((window.count("Tên miền hoặc địa chỉ IP"), window.count("Tác giả")), (0, 0), "cột trái phải ẩn");
        let chart = window.harness.get_by_label_contains("Đồ thị cột của vpn.van-phong.vn").rect();
        assert!(chart.bottom() <= 592.0, "hàng thứ hai phải nằm trọn trong cửa sổ: {chart:?}");
    };
    check(&window);
    let saved = |window: &Window| Store::open(&window.dir.path().join("history.db")).unwrap().settings().unwrap().get("tổng quan").cloned();
    window.wait_for("Thoát chế độ 2 dòng");
    let deadline = Instant::now() + Duration::from_secs(20);
    while saved(&window).as_deref() != Some("2 4 1 0 0") {
        assert!(Instant::now() < deadline, "lựa chọn không được lưu: {:?}", saved(&window));
        std::thread::sleep(Duration::from_millis(5));
    }
    let Window { harness, dir, .. } = window;
    drop(harness);
    let mut window = open_in(dir, Theme::Light, [900.0, 600.0]);
    window.harness.run_steps(3);
    check(&window);
    window.click("Thoát chế độ 2 dòng");
    window.assert_shown("Tên miền hoặc địa chỉ IP");
}

#[test]
fn columns_that_do_not_fit_cannot_be_chosen() {
    let mut window = overview_window([900.0, 600.0]);
    for label in ["Thêm việc với bao-dien-tu.vn", "Chế độ 2 dòng", "Đặt lại dấu", "Không phản hồi"] {
        let rect = window.harness.get_all_by_label(label).next().unwrap().rect();
        assert!(rect.right() <= 892.0, "“{label}” tràn ra ngoài: {rect:?}");
    }
    assert!(window.harness.get_by_label("2 cột").accesskit_node().is_disabled());
    window.harness.set_size(Vec2::new(1700.0, 860.0));
    window.harness.run_steps(3);
    window.click("3 cột");
    let top = |label: &str| window.harness.get_by_label_contains(label).rect().top();
    assert_eq!(top("Thẻ bao-dien-tu.vn"), top("Thẻ vpn.van-phong.vn"));
}

#[test]
fn author_is_named_in_the_side_column() {
    let window = sample_window();
    window.assert_shown("Tác giả");
    window.assert_shown("github.com/lploi91");
}
