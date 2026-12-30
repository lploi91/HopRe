//! Đưa tin và nối bot, với đường đưa tin giả.

use super::*;
use crate::send::book::{self, Account, Book};
use crate::send::{Address, Contact, Token};
use std::net::Ipv4Addr;

const SECRET: &str = "4839574812:AAHdqTcvCH1vGWJxfSeofSAs0K5PALDsaw";
const ZALO: Channel = Channel::Bot(Service::Zalo);

/// Ghi lại mọi tin thay vì gửi đi.
#[derive(Default)]
pub(super) struct Courier {
    /// Các tin đã tới nơi: ở đâu, những dòng nào.
    delivered: Mutex<Vec<(Address, Vec<String>)>>,
    /// Zalo và Telegram đang hỏng thế này.
    failure: Mutex<Option<Failure>>,
    attempts: AtomicUsize,
    /// Những người sắp nhắn cho bot.
    senders: Mutex<Vec<Contact>>,
    listening: AtomicUsize,
    /// Giữ các tin lại trên đường cho tới khi được thả.
    is_holding: AtomicBool,
}

impl Courier {
    fn bot(&self) -> Result<(), Failure> {
        self.attempts.fetch_add(1, Ordering::SeqCst);
        self.failure.lock().unwrap().clone().map_or(Ok(()), Err)
    }
}

impl Carrier for Courier {
    fn deliver(&self, to: &Address, lines: &[String]) -> Result<(), Failure> {
        while self.is_holding.load(Ordering::SeqCst) {
            std::thread::sleep(Duration::from_millis(2));
        }
        if *to != Address::Desktop {
            self.bot()?;
        }
        self.delivered.lock().unwrap().push((to.clone(), lines.to_vec()));
        Ok(())
    }
    fn bot_name(&self, service: Service, token: &Token) -> Result<String, Failure> {
        assert_eq!(*token, Token::find(SECRET).unwrap());
        self.bot().map(|()| format!("bot.{service}"))
    }
    fn listen(&self, _: Service, _: &Token, next: &mut i64) -> Result<Vec<Contact>, Failure> {
        self.bot()?;
        self.listening.fetch_add(1, Ordering::SeqCst);
        *next += 1;
        Ok(std::mem::take(&mut *self.senders.lock().unwrap()))
    }
}

fn lan() -> Contact {
    Contact { chat: "77".into(), name: "Lan".into() }
}

fn chat(contact: &Contact) -> Address {
    Address::Chat { service: Service::Zalo, token: Token::find(SECRET).unwrap(), chat: contact.chat.clone() }
}

fn later() -> Failure {
    Failure::Later { reason: "không có mạng".into(), after: None }
}

impl Lab {
    /// Đã nối Zalo từ lần chạy trước.
    fn with_zalo() -> Self {
        let lab = Self::new();
        let mut book = Book::default();
        let token = Token::find(SECRET).unwrap();
        book.set_account(Service::Zalo, Some(Account { on: true, token, bot: "bot.abc".into(), contact: lan() }));
        book.save(&lab.book_path()).unwrap();
        lab
    }
    fn book_path(&self) -> std::path::PathBuf {
        self.path().with_file_name(book::FILE)
    }
    fn fail(&self, failure: impl Into<Option<Failure>>) {
        *self.courier.failure.lock().unwrap() = failure.into();
    }
    /// Các tin đã tới một nơi, mỗi tin gộp thành một chuỗi, bỏ giờ giấc.
    fn sent(&self, to: &Address) -> Vec<String> {
        // Bỏ từ giờ đầu tiên trở đi, cùng chữ "từ" hay "lúc" đứng trước nó.
        let plain = |line: &String| {
            let words: Vec<&str> = line.split(' ').collect();
            let time = words.iter().position(|word| word.trim_end_matches(',').len() == 8 && word.matches(':').count() == 2);
            words[..time.map_or(words.len(), |time| time - 1)].join(" ")
        };
        let delivered = self.courier.delivered.lock().unwrap();
        delivered
            .iter()
            .filter(|(place, _)| place == to)
            .map(|(_, lines)| lines.iter().map(plain).collect::<Vec<_>>().join(" | "))
            .collect()
    }
}

/// Đích đang trả lời, rồi im.
fn go_silent(lab: &Lab, monitor: &Monitor) {
    lab.network.play(DEST, rounds(now_ms() - 60_000, &[(5, "1 2 D"), (3, "1 2 *")]));
    if monitor.state().targets.is_empty() {
        monitor.add("9.9.9.9", Family::Auto);
    }
    wait_for(monitor, "mất kết nối", |s| s.troubles() == 1);
}

fn come_back(lab: &Lab, monitor: &Monitor) {
    lab.network.play(DEST, rounds(now_ms() - 40_000, &[(1, "1 2 D")]));
    wait_for(monitor, "có lại", |s| s.troubles() == 0);
}

const DOWN: &str = "🔴 9.9.9.9: mất kết nối";
const UP: &str = "🟢 9.9.9.9: có kết nối lại";

#[test]
fn outage_is_told_everywhere_that_is_on() {
    let lab = Lab::with_zalo();
    // Không có việc gì khác gọi luồng gom dậy, thì tới giờ gửi nó cũng phải tự dậy.
    let monitor = lab.start_at(Pace { names: Duration::from_secs(3600), ..lab.pace() });
    assert_eq!(Channel::ALL.map(|channel| monitor.state().outlet(channel).is_on), [true, true, false]);
    go_silent(&lab, &monitor);
    let everywhere = [Address::Desktop, chat(&lan())];
    wait_for(&monitor, "tin về lúc hỏng", |_| everywhere.iter().all(|place| lab.sent(place) == [DOWN]));
    come_back(&lab, &monitor);
    wait_for(&monitor, "tin về lúc có lại", |_| everywhere.iter().all(|place| lab.sent(place) == [DOWN, UP]));
    wait_for(&monitor, "đã yên", |s| s.outlet(ZALO).waiting == 0 && matches!(s.outlet(ZALO).latest, Some(Delivery::Arrived(_))));
}

#[test]
fn everyone_down_at_once_is_one_line() {
    let lab = Lab::with_zalo();
    let monitor = lab.start();
    let addresses = [DEST, IpAddr::V4(Ipv4Addr::new(8, 8, 8, 8)), IpAddr::V4(Ipv4Addr::new(1, 1, 1, 1))];
    addresses.iter().for_each(|addr| monitor.add(&addr.to_string(), Family::Auto));
    wait_for(&monitor, "ba đích", |s| s.targets.len() == 3);
    monitor.set_paused(3, true);
    wait_for(&monitor, "một đích tạm dừng", |s| s.targets[2].row.paused);
    let start = now_ms() - 60_000;
    addresses[..2].iter().for_each(|addr| lab.network.play(*addr, rounds(start, &[(5, "1 2 D"), (3, "1 2 *")])));
    wait_for(&monitor, "tin chung", |_| lab.sent(&chat(&lan())) == ["🔴 Cả 2 đích: mất kết nối"]);
}

#[test]
fn messages_wait_for_the_network() {
    let lab = Lab::with_zalo();
    lab.fail(later());
    let monitor = lab.start();
    go_silent(&lab, &monitor);
    let failed = Some(Delivery::Failed { reason: "không có mạng".into(), is_final: false });
    wait_for(&monitor, "chưa gửi được", |s| (s.outlet(ZALO).waiting, &s.outlet(ZALO).latest) == (1, &failed));
    wait_for(&monitor, "thử lại vài lần", |_| lab.courier.attempts.load(Ordering::SeqCst) >= 3);
    lab.fail(None);
    wait_for(&monitor, "tin tới nơi", |s| s.outlet(ZALO).waiting == 0 && lab.sent(&chat(&lan())) == [DOWN]);
    assert_eq!(lab.sent(&Address::Desktop), [DOWN], "nơi khác thì không bị ảnh hưởng");
}

#[test]
fn unsent_news_survives_a_restart() {
    let lab = Lab::with_zalo();
    lab.fail(later());
    let monitor = lab.start();
    go_silent(&lab, &monitor);
    come_back(&lab, &monitor);
    wait_for(&monitor, "đang đợi", |s| s.outlet(ZALO).waiting == 1);
    drop(monitor);
    assert!(lab.sent(&chat(&lan())).is_empty());
    lab.fail(None);
    let monitor = lab.start();
    wait_for(&monitor, "tin cũ tới nơi", |_| lab.sent(&chat(&lan())) == ["🟢 9.9.9.9: mất kết nối"]);
    drop(monitor);
    let monitor = lab.start();
    std::thread::sleep(Duration::from_millis(100));
    assert_eq!((lab.sent(&chat(&lan())).len(), monitor.state().outlet(ZALO).waiting), (1, 0), "không gửi lại lần nữa");
}

#[test]
fn interrupted_outage_is_settled() {
    let lab = Lab::with_zalo();
    let monitor = lab.start();
    go_silent(&lab, &monitor);
    wait_for(&monitor, "tin về lúc hỏng", |_| lab.sent(&chat(&lan())) == [DOWN]);
    drop(monitor);
    let monitor = lab.start();
    std::thread::sleep(Duration::from_millis(100));
    assert_eq!(lab.sent(&chat(&lan())).len(), 1, "chưa đo được gì thì chưa nói");
    lab.network.play(DEST, rounds(now_ms() - 9000, &[(2, "1 2 *")]));
    wait_for(&monitor, "hai vòng nữa", |s| s.targets[0].recent.len() == 10);
    std::thread::sleep(Duration::from_millis(100));
    assert_eq!(lab.sent(&chat(&lan())).len(), 1, "vẫn chưa có lại thì chưa nói");
    lab.network.play(DEST, rounds(now_ms() - 5000, &[(1, "1 2 D")]));
    wait_for(&monitor, "tin về lúc xem lại", |_| lab.sent(&chat(&lan()))[1..] == ["🟢 9.9.9.9: đang có kết nối, kiểm tra"]);

    // Cổng cũng thế, khi tạm dừng rồi theo dõi lại.
    lab.answer(WEB, Outcome::Refused);
    monitor.add_port(1, WEB);
    lab.answer(WEB, OPEN);
    wait_for(&monitor, "cổng chạy", |s| s.targets[0].ports.iter().any(|port| port.answers));
    lab.answer(WEB, Outcome::Refused);
    wait_for(&monitor, "tin về cổng", |_| lab.sent(&chat(&lan()))[2..] == ["🔴 9.9.9.9: cổng TCP 443 bị từ chối"]);
    monitor.set_paused(1, true);
    wait_for(&monitor, "đã dừng", |s| s.troubles() == 0);
    lab.answer(WEB, OPEN);
    monitor.set_paused(1, false);
    wait_for(&monitor, "tin về lúc xem lại", |_| lab.sent(&chat(&lan()))[3..] == ["🟢 9.9.9.9: cổng TCP 443 đang chạy, kiểm tra"]);
}

#[test]
fn unwanted_news_is_not_sent() {
    let lab = Lab::with_zalo();
    lab.fail(later());
    let monitor = lab.start();
    go_silent(&lab, &monitor);
    wait_for(&monitor, "đang đợi", |s| s.outlet(ZALO).waiting == 1);
    monitor.set_rules(1, Rules { down: false, ..Rules::default() });
    wait_for(&monitor, "thôi báo mất kết nối", |s| s.outlet(ZALO).waiting == 0);
    monitor.set_rules(1, Rules::default());
    come_back(&lab, &monitor);
    wait_for(&monitor, "đang đợi", |s| s.outlet(ZALO).waiting == 1);
    monitor.remove(1);
    wait_for(&monitor, "xoá đích thì thôi", |s| s.targets.is_empty() && s.outlet(ZALO).waiting == 0);

    monitor.add("9.9.9.9", Family::Auto);
    go_silent(&lab, &monitor);
    wait_for(&monitor, "đang đợi", |s| s.outlet(ZALO).waiting == 1);
    monitor.set_channel(ZALO, false);
    wait_for(&monitor, "tắt thì thôi", |s| s.outlet(ZALO).waiting == 0 && !s.outlet(ZALO).is_on);
    monitor.set_channel(Channel::Desktop, false);
    wait_for(&monitor, "tắt cả hai", |s| !s.outlet(Channel::Desktop).is_on);
    lab.fail(None);
    let before = lab.sent(&Address::Desktop).len();
    come_back(&lab, &monitor);
    std::thread::sleep(Duration::from_millis(100));
    assert_eq!((lab.sent(&chat(&lan())).len(), lab.sent(&Address::Desktop).len()), (0, before));
    drop(monitor);
    assert_eq!(Channel::ALL.map(|channel| lab.start().state().outlet(channel).is_on), [false; 3], "nhớ là đã tắt");
}

#[test]
fn removed_port_is_not_talked_about() {
    let lab = Lab::with_zalo();
    lab.fail(later());
    let monitor = watching(&lab, WEB);
    lab.answer(WEB, Outcome::Refused);
    wait_for(&monitor, "đang đợi", |s| s.outlet(ZALO).waiting == 1);
    monitor.remove_port(1, WEB);
    wait_for(&monitor, "bỏ cổng thì thôi", |s| s.targets[0].ports.is_empty() && s.outlet(ZALO).waiting == 0);
}

#[test]
fn refused_message_does_not_block_the_next() {
    let lab = Lab::with_zalo();
    lab.fail(Failure::Refused("nội dung bị cấm".into()));
    let monitor = lab.start();
    go_silent(&lab, &monitor);
    let refused = Some(Delivery::Failed { reason: "nội dung bị cấm".into(), is_final: true });
    wait_for(&monitor, "bị trả lại", |s| (s.outlet(ZALO).waiting, &s.outlet(ZALO).latest) == (0, &refused));
    lab.fail(None);
    come_back(&lab, &monitor);
    wait_for(&monitor, "tin sau vẫn đi", |_| lab.sent(&chat(&lan())) == [UP]);
}

#[test]
fn dead_token_waits_for_the_user() {
    let lab = Lab::with_zalo();
    lab.fail(Failure::Stuck("mã đã bị thay".into()));
    let monitor = lab.start();
    go_silent(&lab, &monitor);
    let stuck = Some(Delivery::Failed { reason: "mã đã bị thay".into(), is_final: true });
    wait_for(&monitor, "tin mắc kẹt", |s| (s.outlet(ZALO).waiting, &s.outlet(ZALO).latest) == (1, &stuck));
    let attempts = lab.courier.attempts.load(Ordering::SeqCst);
    std::thread::sleep(Duration::from_millis(300));
    assert_eq!(lab.courier.attempts.load(Ordering::SeqCst), attempts, "không gửi lại vô ích");
    lab.fail(None);
    monitor.try_channel(ZALO);
    wait_for(&monitor, "tin thử rồi tới tin đang đợi", |s| {
        s.outlet(ZALO).waiting == 0 && lab.sent(&chat(&lan())) == ["Đây là tin thử. Khi có cảnh báo, tin sẽ hiện ở đây như thế này.", DOWN]
    });
}

#[test]
fn trial_tells_how_it_went() {
    let lab = Lab::with_zalo();
    let monitor = lab.start();
    monitor.try_channel(Channel::Desktop);
    wait_for(&monitor, "thông báo thử", |s| matches!(s.outlet(Channel::Desktop).latest, Some(Delivery::Arrived(_))));
    assert_eq!(lab.sent(&Address::Desktop).len(), 1);
    lab.fail(later());
    monitor.try_channel(ZALO);
    wait_for(
        &monitor,
        "thử hỏng",
        |s| matches!(&s.outlet(ZALO).latest, Some(Delivery::Failed { reason, .. }) if reason == "không có mạng"),
    );
    // Tắt đi trong lúc tin thử đang trên đường: vẫn cho biết kết quả. Ngắt hẳn thì thôi.
    lab.courier.is_holding.store(true, Ordering::SeqCst);
    monitor.try_channel(ZALO);
    wait_for(&monitor, "đang thử", |s| s.outlet(ZALO).latest == Some(Delivery::Trying));
    monitor.set_channel(ZALO, false);
    wait_for(&monitor, "đã tắt", |s| !s.outlet(ZALO).is_on);
    lab.courier.is_holding.store(false, Ordering::SeqCst);
    wait_for(&monitor, "kết quả", |s| matches!(s.outlet(ZALO).latest, Some(Delivery::Failed { .. })));
    monitor.set_channel(ZALO, true);
    monitor.set_channel(ZALO, false);
    wait_for(&monitor, "tắt thì thôi nhắc chuyện cũ", |s| s.outlet(ZALO).latest.is_none());
    lab.courier.is_holding.store(true, Ordering::SeqCst);
    monitor.try_channel(ZALO);
    monitor.unlink(Service::Zalo);
    wait_for(&monitor, "đã ngắt", |s| s.outlet(ZALO).link.is_none());
    lab.courier.is_holding.store(false, Ordering::SeqCst);
    std::thread::sleep(Duration::from_millis(30));
    assert_eq!(monitor.state().outlet(ZALO).latest, None);

    monitor.try_channel(Channel::Bot(Service::Telegram));
    monitor.set_channel(Channel::Desktop, true);
    std::thread::sleep(Duration::from_millis(30));
    assert_eq!(monitor.state().outlet(Channel::Bot(Service::Telegram)).latest, None, "chưa nối thì không có gì để thử");
}

fn step(state: &State) -> Option<Step> {
    state.pairing.as_ref().map(|pairing| pairing.step)
}

#[test]
fn sender_must_be_confirmed() {
    let lab = Lab::new();
    let monitor = lab.start();
    monitor.pair(Service::Zalo, &format!("Mã bot của bạn: {SECRET}"));
    wait_for(&monitor, "đợi người nhận", |s| step(s) == Some(Step::Listening));
    assert_eq!(monitor.state().pairing.as_ref().unwrap().bot, "bot.Zalo");
    let stranger = Contact { chat: "13".into(), name: "Người lạ".into() };
    lab.courier.senders.lock().unwrap().extend([stranger.clone(), lan(), stranger.clone()]);
    wait_for(&monitor, "hai người nhắn", |s| s.pairing.as_ref().unwrap().heard == [stranger.clone(), lan()]);
    assert_eq!(lab.courier.delivered.lock().unwrap().len(), 0, "chưa chọn ai thì chưa gửi gì");
    assert!(!lab.book_path().exists() && monitor.state().outlet(ZALO).link.is_none());

    monitor.accept(lan());
    wait_for(&monitor, "đã nối", |s| step(s) == Some(Step::Done));
    assert_eq!(lab.sent(&chat(&lan())), ["Từ nay HopRe sẽ gửi cảnh báo vào đây."]);
    assert_eq!(monitor.state().outlet(ZALO).link, Some(Link { bot: "bot.Zalo".into(), name: "Lan".into() }));
    std::thread::sleep(Duration::from_millis(30));
    let heard = lab.courier.listening.load(Ordering::SeqCst);
    std::thread::sleep(Duration::from_millis(50));
    assert_eq!(lab.courier.listening.load(Ordering::SeqCst), heard, "nối xong thì thôi nghe");
    go_silent(&lab, &monitor);
    wait_for(&monitor, "cảnh báo tới đúng người", |_| lab.sent(&chat(&lan())).last().is_some_and(|line| line == DOWN));
    assert!(lab.sent(&chat(&stranger)).is_empty());
    drop(monitor);
    assert!(lab.start().state().outlet(ZALO).is_on, "mở lại thì vẫn nối");
}

#[test]
fn greeting_that_fails_can_be_repeated() {
    let lab = Lab::new();
    let monitor = lab.start();
    monitor.pair(Service::Zalo, SECRET);
    lab.courier.senders.lock().unwrap().push(lan());
    wait_for(&monitor, "có người nhắn", |s| s.pairing.as_ref().is_some_and(|pairing| pairing.heard.len() == 1));
    lab.fail(later());
    wait_for(&monitor, "không nghe được", |s| s.pairing.as_ref().unwrap().problem.is_some());
    monitor.accept(lan());
    wait_for(&monitor, "không gửi được lời chào", |s| s.pairing.as_ref().unwrap().unsent.as_deref() == Some("không có mạng"));
    assert!(step(&monitor.state()) == Some(Step::Listening) && monitor.state().outlet(ZALO).link.is_none());
    lab.fail(None);
    wait_for(&monitor, "lại nghe được", |s| s.pairing.as_ref().unwrap().problem.is_none());
    assert_eq!(monitor.state().pairing.as_ref().unwrap().unsent.as_deref(), Some("không có mạng"), "vẫn nói vì sao chưa nối được");
    monitor.accept(lan());
    wait_for(&monitor, "đã nối", |s| step(s) == Some(Step::Done));
}

#[test]
fn wrong_token_is_explained() {
    let lab = Lab::new();
    let monitor = lab.start();
    let problem = |state: &State| state.pairing.as_ref().and_then(|pairing| pairing.problem.clone()).unwrap_or_default();
    monitor.pair(Service::Zalo, "xin chào");
    wait_for(&monitor, "không có mã", |s| step(s) == Some(Step::Token) && problem(s).contains("không thấy mã"));
    lab.fail(Failure::Stuck("mã của bot không đúng".into()));
    monitor.pair(Service::Zalo, SECRET);
    wait_for(&monitor, "mã sai", |s| step(s) == Some(Step::Token) && problem(s) == "mã của bot không đúng");
    monitor.stop_pairing();
    wait_for(&monitor, "đã thôi", |s| s.pairing.is_none());
    assert!(!lab.book_path().exists());
}

#[test]
fn abandoned_pairing_changes_nothing() {
    let lab = Lab::new();
    let monitor = lab.start();
    monitor.pair(Service::Telegram, SECRET);
    wait_for(&monitor, "đợi người nhận", |s| step(s) == Some(Step::Listening));
    // Lần nối trước, với mã khác, giờ mới báo về.
    let other = || Token::find("55555:AAAAAAAAAAAAAAAAAAAA").unwrap();
    monitor.send(Message::Heard { token: other(), result: Ok(vec![lan()]) });
    monitor.send(Message::Introduced { token: other(), result: Err(later()) });
    monitor.send(Message::Greeted { token: other(), contact: lan(), result: Ok(()) });
    std::thread::sleep(Duration::from_millis(30));
    assert!(step(&monitor.state()) == Some(Step::Listening) && monitor.state().pairing.as_ref().unwrap().heard.is_empty());
    monitor.stop_pairing();
    monitor.accept(lan());
    std::thread::sleep(Duration::from_millis(50));
    assert!(monitor.state().pairing.is_none() && lab.courier.delivered.lock().unwrap().is_empty());
}

#[test]
fn unlinked_bot_is_forgotten() {
    let lab = Lab::with_zalo();
    let monitor = lab.start();
    monitor.unlink(Service::Zalo);
    wait_for(&monitor, "đã ngắt", |s| s.outlet(ZALO).link.is_none() && !s.outlet(ZALO).is_on);
    assert!(!std::fs::read_to_string(lab.book_path()).unwrap().contains("AAHdq"));
    go_silent(&lab, &monitor);
    wait_for(&monitor, "chỉ còn màn hình", |_| lab.sent(&Address::Desktop) == [DOWN]);
    assert!(lab.sent(&chat(&lan())).is_empty());
}

#[test]
fn new_link_takes_over_what_was_waiting() {
    let lab = Lab::with_zalo();
    lab.fail(Failure::Stuck("mã đã bị thay".into()));
    let monitor = lab.start();
    go_silent(&lab, &monitor);
    wait_for(&monitor, "tin mắc kẹt", |s| s.outlet(ZALO).waiting == 1 && s.outlet(ZALO).latest.is_some());
    lab.fail(None);
    monitor.pair(Service::Zalo, SECRET);
    let minh = Contact { chat: "88".into(), name: "Minh".into() };
    lab.courier.senders.lock().unwrap().push(minh.clone());
    wait_for(&monitor, "có người nhắn", |s| s.pairing.as_ref().is_some_and(|pairing| pairing.heard.len() == 1));
    monitor.accept(minh.clone());
    wait_for(&monitor, "tin đang đợi tới người mới", |_| lab.sent(&chat(&minh)).last().is_some_and(|line| line == DOWN));
}

#[test]
fn history_has_no_token() {
    let lab = Lab::with_zalo();
    let monitor = lab.start();
    go_silent(&lab, &monitor);
    wait_for(&monitor, "tin tới nơi", |_| !lab.sent(&chat(&lan())).is_empty());
    monitor.pair(Service::Telegram, SECRET);
    wait_for(&monitor, "đợi người nhận", |s| step(s) == Some(Step::Listening));
    drop(monitor);
    for entry in std::fs::read_dir(lab.dir.path()).unwrap().map(Result::unwrap).filter(|entry| entry.file_name() != book::FILE) {
        let bytes = std::fs::read(entry.path()).unwrap();
        assert!(!bytes.windows(10).any(|part| part == &SECRET.as_bytes()[..10]), "{:?} có mã của bot", entry.file_name());
    }
}

#[test]
fn damaged_book_is_reported() {
    let lab = Lab::new();
    std::fs::write(lab.book_path(), "{").unwrap();
    let monitor = lab.start();
    assert!(monitor.state().book_error.as_ref().unwrap().contains(book::FILE));
    monitor.set_channel(Channel::Desktop, true);
    wait_for(&monitor, "đã ghi lại", |s| s.book_error.is_none());
    std::fs::remove_file(lab.book_path()).unwrap();
    std::fs::create_dir(lab.book_path()).unwrap();
    monitor.set_channel(Channel::Desktop, false);
    wait_for(&monitor, "không ghi được", |s| s.book_error.as_ref().is_some_and(|error| error.contains("Không lưu được")));
}
