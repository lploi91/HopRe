//! Đưa các sự việc tới những nơi nhận tin, và nối bot với người nhận.

use super::{Collector, Message, Pace, State, lock};
use crate::NAME;
use crate::alert::{EventRow, Topic};
use crate::model::{Millis, now_ms};
use crate::send::book::{self, Account, Book};
use crate::send::queue::{Post, Queue};
use crate::send::text::{self, Fact};
use crate::send::{Address, Carrier, Channel, Contact, Failure, Service, Token};
use crate::store::Store;
use crate::{tr, trf};
use anyhow::Result;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::Sender;
use std::thread;
use std::time::{Duration, Instant};

/// Một nơi nhận tin, như người dùng thấy.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Outlet {
    pub is_on: bool,
    /// Bot đã nối và người nhận tin của nó. Thông báo trên màn hình thì không có.
    pub link: Option<Link>,
    /// Số sự việc đang đợi gửi.
    pub waiting: usize,
    /// Kết quả của tin gần nhất, kể cả tin thử.
    pub latest: Option<Delivery>,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Link {
    pub bot: String,
    pub name: String,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Delivery {
    /// Tin thử đang trên đường.
    Trying,
    Arrived(Millis),
    /// `is_final` là sẽ không tự gửi lại.
    Failed {
        reason: String,
        is_final: bool,
    },
}

/// Việc nối một bot, đang tới đâu.
#[derive(Clone, Debug)]
pub struct Pairing {
    pub service: Service,
    pub step: Step,
    /// Tên bot, từ [`Step::Listening`] trở đi.
    pub bot: String,
    /// Những ai đã nhắn cho bot.
    pub heard: Vec<Contact>,
    /// Vì sao mã chưa dùng được, hoặc chưa nghe được ai nhắn.
    pub problem: Option<String>,
    /// Vì sao lời chào vừa rồi không tới được người nhận.
    pub unsent: Option<String>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Step {
    /// Đợi người dùng dán mã của bot.
    Token,
    /// Đang hỏi xem mã có đúng không.
    Checking,
    /// Đợi người nhận nhắn cho bot.
    Listening,
    /// Đang gửi lời chào tới người vừa chọn.
    Greeting,
    Done,
}

impl State {
    pub fn outlet(&self, channel: Channel) -> &Outlet {
        &self.outlets[channel.index()]
    }
}

/// Mọi thứ cần để đưa tin.
pub(super) struct Desk {
    carrier: Arc<dyn Carrier>,
    book: Book,
    path: PathBuf,
    /// Theo thứ tự của [`Channel::ALL`].
    queues: [Queue; 3],
    pair: Option<Pair>,
}

/// Bot đang được nối.
struct Pair {
    service: Service,
    token: Token,
    bot: String,
    /// Bảo luồng nghe tin dừng lại.
    stop: Arc<AtomicBool>,
}

impl Drop for Pair {
    fn drop(&mut self) {
        self.stop.store(true, Ordering::Relaxed);
    }
}

impl Desk {
    /// Mở lại các nơi nhận, cùng những gì chưa kịp gửi ở lần chạy trước. `history` là tệp lịch sử đo.
    pub(super) fn open(carrier: Arc<dyn Carrier>, history: &Path, store: &Store, pace: &Pace, state: &mut State) -> Result<Self> {
        let path = history.with_file_name(book::FILE);
        let book = Book::load(&path).unwrap_or_else(|reason| {
            state.book_error = Some(reason);
            Book::default()
        });
        let (now, clock) = (Instant::now(), now_ms());
        let bot = |service| -> Result<Queue> {
            let posts = if book.is_on(Channel::Bot(service)) { store.posts(service)? } else { Vec::new() };
            Ok(Queue::new(pace.chat, posts, now, clock))
        };
        let queues = [Queue::new(pace.desktop, Vec::new(), now, clock), bot(Service::Zalo)?, bot(Service::Telegram)?];
        let desk = Self { carrier, book, path, queues, pair: None };
        desk.show(state);
        Ok(desk)
    }

    /// Lúc sớm nhất có tin phải gửi.
    pub(super) fn due(&self) -> Option<Instant> {
        self.queues.iter().filter_map(Queue::due).min()
    }

    /// Cho người dùng thấy các nơi nhận hiện ra sao.
    fn show(&self, state: &mut State) {
        for (channel, outlet) in Channel::ALL.into_iter().zip(&mut state.outlets) {
            let account = if let Channel::Bot(service) = channel { self.book.account(service) } else { None };
            outlet.is_on = self.book.is_on(channel);
            outlet.link = account.map(|account| Link { bot: account.bot.clone(), name: account.contact.name.clone() });
            outlet.waiting = self.queues[channel.index()].waiting();
        }
    }

    /// Các nơi nhận đang bật được biết những sự việc này.
    pub(super) fn note(&mut self, events: &[EventRow]) {
        let now = Instant::now();
        for channel in Channel::ALL.into_iter().filter(|channel| self.book.is_on(*channel)) {
            events.iter().for_each(|event| self.queues[channel.index()].note(event, now));
        }
    }

    /// Thôi kể về một đích, hoặc chỉ một chuyện của đích đó.
    pub(super) fn forget(&mut self, target: i64, topic: Option<Topic>) {
        self.queues.iter_mut().for_each(|queue| queue.forget(target, topic, Instant::now()));
    }

    /// Đo lại một đích sau khi phải bỏ dở. `is_fine` cho biết điều gì nay đã bình thường.
    pub(super) fn settle(&mut self, target: i64, at: Millis, is_fine: impl Fn(Topic) -> bool) {
        for queue in &mut self.queues {
            let fine: Vec<Topic> = queue.unsettled(target).filter(|topic| is_fine(*topic)).collect();
            fine.into_iter().for_each(|topic| queue.settle(target, topic, at, Instant::now()));
        }
    }
}

/// Lời gửi tới người nhận khi vừa nối xong.
fn greeting() -> String {
    trf!("Từ nay {NAME} sẽ gửi cảnh báo vào đây.", "{NAME} will send alerts here from now on.")
}

fn trial() -> String {
    tr!("Đây là tin thử. Khi có cảnh báo, tin sẽ hiện ở đây như thế này.", "This is a test message. Alerts will appear here like this.")
        .into()
}

impl Collector {
    /// Gửi đi những gì đã tới lúc, và nhớ những gì còn dở.
    pub(super) fn dispatch(&mut self) {
        for channel in Channel::ALL {
            let queue = &mut self.desk.queues[channel.index()];
            if let Some((flight, posts)) = queue.take(Instant::now(), now_ms())
                && let Some(to) = self.desk.book.address(channel)
            {
                let lines = self.compose(posts);
                self.post(to, lines, move |_, result| Message::Delivered { channel, flight, result });
            }
            if let Some(posts) = self.desk.queues[channel.index()].changes()
                && let Channel::Bot(service) = channel
                && let Err(error) = self.store.save_posts(service, &posts)
            {
                self.note_disk(Err(error));
            }
        }
        let mut state = lock(&self.state);
        for (outlet, queue) in state.outlets.iter_mut().zip(&self.desk.queues) {
            outlet.waiting = queue.waiting();
        }
    }

    fn compose(&self, posts: Vec<Post>) -> Vec<String> {
        let state = lock(&self.state);
        let tell = |post: Post| {
            let target = state.target(post.event.target)?;
            let change = post.event.route().and_then(|route| target.change(route));
            Some(Fact { host: target.row.name(), change, post })
        };
        let facts = posts.into_iter().filter_map(tell).collect();
        let watched = state.targets.iter().filter(|target| !target.row.paused).count();
        text::lines(facts, watched, now_ms())
    }

    /// Gửi ở một luồng riêng, rồi báo lại kết quả bằng tin mà `report` soạn.
    fn post(&self, to: Address, lines: Vec<String>, report: impl FnOnce(Address, Result<(), Failure>) -> Message + Send + 'static) {
        let (carrier, inbox) = (self.desk.carrier.clone(), self.inbox.clone());
        thread::spawn(move || {
            let result = carrier.deliver(&to, &lines);
            let _ = inbox.send(report(to, result));
        });
    }

    pub(super) fn delivered(&mut self, channel: Channel, flight: u64, result: Result<(), Failure>) {
        let (queue, now) = (&mut self.desk.queues[channel.index()], Instant::now());
        let is_mine = match &result {
            Ok(()) | Err(Failure::Refused(_)) => queue.delivered(flight, now),
            Err(Failure::Later { after, .. }) => queue.failed(flight, now, *after),
            Err(Failure::Stuck(_)) => queue.stick(flight),
        };
        if is_mine {
            self.note_delivery(channel, Some(outcome(result)));
        }
    }

    fn note_delivery(&self, channel: Channel, latest: Option<Delivery>) {
        lock(&self.state).outlets[channel.index()].latest = latest;
    }

    pub(super) fn set_channel(&mut self, channel: Channel, on: bool) {
        self.desk.book.set_on(channel, on);
        if !on {
            self.desk.queues[channel.index()].clear();
            self.note_delivery(channel, None);
        }
        self.save_book();
    }

    pub(super) fn try_channel(&mut self, channel: Channel) {
        if let Some(to) = self.desk.book.address(channel) {
            self.note_delivery(channel, Some(Delivery::Trying));
            self.post(to, vec![trial()], move |to, result| Message::Tried { channel, to, result });
        }
    }

    pub(super) fn tried(&mut self, channel: Channel, to: Address, result: Result<(), Failure>) {
        // Có thể người dùng đã nối sang bot khác trong lúc tin thử đang trên đường.
        if self.desk.book.address(channel) == Some(to) {
            if result.is_ok() {
                self.desk.queues[channel.index()].resume();
            }
            self.note_delivery(channel, Some(outcome(result)));
        }
    }

    fn save_book(&mut self) {
        let saved = self.desk.book.save(&self.desk.path);
        let mut state = lock(&self.state);
        state.book_error = saved.err().map(|error| trf!("Không lưu được các nơi nhận: {error}", "Cannot save the recipients: {error}"));
        self.desk.show(&mut state);
    }

    /// Bắt đầu nối bot có mã nằm trong `text`.
    pub(super) fn pair(&mut self, service: Service, text: &str) {
        let token = Token::find(text);
        let step = if token.is_some() { Step::Checking } else { Step::Token };
        let missing = || {
            tr!(
                "không thấy mã nào trong đoạn vừa dán. Mã gồm một dãy số, dấu hai chấm, rồi nhiều chữ và số",
                "no token found in the pasted text. A token is a series of digits, a colon, then many letters and digits"
            )
            .to_owned()
        };
        let problem = token.is_none().then(missing);
        // Bỏ bot đang nối dở, nếu có.
        self.desk.pair = token.map(|token| {
            let stop = Arc::new(AtomicBool::new(false));
            let ear = Ear { service, token: token.clone(), stop: stop.clone(), rest: self.pace.listen };
            let (carrier, inbox) = (self.desk.carrier.clone(), self.inbox.clone());
            thread::spawn(move || ear.listen(&*carrier, &inbox));
            Pair { service, token, bot: String::new(), stop }
        });
        let pairing = Pairing { service, step, bot: String::new(), heard: Vec::new(), problem, unsent: None };
        lock(&self.state).pairing = Some(pairing);
    }

    pub(super) fn stop_pairing(&mut self) {
        self.desk.pair = None;
        lock(&self.state).pairing = None;
    }

    /// Bot đang được nối, nếu mã đúng là mã này. Lần nối trước có thể còn báo về.
    fn paired(&mut self, token: &Token) -> Option<&mut Pair> {
        self.desk.pair.as_mut().filter(|pair| pair.token == *token)
    }

    fn with_pairing(&self, change: impl FnOnce(&mut Pairing)) {
        if let Some(pairing) = &mut lock(&self.state).pairing {
            change(pairing);
        }
    }

    pub(super) fn introduced(&mut self, token: &Token, result: Result<String, Failure>) {
        let Some(pair) = self.paired(token) else { return };
        match result {
            Ok(bot) => {
                pair.bot.clone_from(&bot);
                self.with_pairing(|pairing| (pairing.step, pairing.bot) = (Step::Listening, bot));
            }
            Err(failure) => {
                self.desk.pair = None;
                self.with_pairing(|pairing| (pairing.step, pairing.problem) = (Step::Token, Some(failure.reason().to_owned())));
            }
        }
    }

    pub(super) fn heard(&mut self, token: &Token, result: Result<Vec<Contact>, Failure>) {
        if self.paired(token).is_none() {
            return;
        }
        self.with_pairing(|pairing| {
            pairing.problem = result.as_ref().err().map(|failure| failure.reason().to_owned());
            for contact in result.unwrap_or_default() {
                if pairing.heard.iter().all(|known| known.chat != contact.chat) {
                    pairing.heard.push(contact);
                }
            }
        });
    }

    /// Người dùng đã chọn người nhận. Gửi được lời chào thì mới coi là nối xong.
    pub(super) fn accept(&mut self, contact: Contact) {
        let Some(Pair { service, token, .. }) = &self.desk.pair else { return };
        let (to, token) = (Address::Chat { service: *service, token: token.clone(), chat: contact.chat.clone() }, token.clone());
        self.post(to, vec![greeting()], move |_, result| Message::Greeted { token, contact, result });
        self.with_pairing(|pairing| (pairing.step, pairing.unsent) = (Step::Greeting, None));
    }

    pub(super) fn greeted(&mut self, token: &Token, contact: Contact, result: Result<(), Failure>) {
        let Some(pair) = self.paired(token) else { return };
        if let Err(failure) = result {
            return self.with_pairing(|pairing| (pairing.step, pairing.unsent) = (Step::Listening, Some(failure.reason().to_owned())));
        }
        let (service, bot) = (pair.service, pair.bot.clone());
        self.desk.pair = None;
        self.desk.book.set_account(service, Some(Account { on: true, token: token.clone(), bot, contact }));
        // Những tin mắc kẹt ở bot cũ thì nay gửi qua bot mới.
        self.desk.queues[Channel::Bot(service).index()].resume();
        self.save_book();
        self.note_delivery(Channel::Bot(service), Some(Delivery::Arrived(now_ms())));
        self.with_pairing(|pairing| pairing.step = Step::Done);
    }

    pub(super) fn unlink(&mut self, service: Service) {
        self.desk.book.set_account(service, None);
        self.desk.queues[Channel::Bot(service).index()].clear();
        self.note_delivery(Channel::Bot(service), None);
        self.save_book();
    }
}

fn outcome(result: Result<(), Failure>) -> Delivery {
    match result {
        Ok(()) => Delivery::Arrived(now_ms()),
        Err(failure) => {
            let is_final = !matches!(failure, Failure::Later { .. });
            Delivery::Failed { reason: failure.reason().to_owned(), is_final }
        }
    }
}

/// Nghe xem ai nhắn cho bot, ở một luồng riêng.
struct Ear {
    service: Service,
    token: Token,
    stop: Arc<AtomicBool>,
    /// Không nghe thấy gì thì nghỉ chừng này rồi mới hỏi tiếp.
    rest: Duration,
}

impl Ear {
    fn listen(self, carrier: &dyn Carrier, inbox: &Sender<Message>) {
        let Self { service, token, stop, rest } = self;
        let result = carrier.bot_name(service, &token);
        let is_known = result.is_ok();
        let _ = inbox.send(Message::Introduced { token: token.clone(), result });
        let mut next = 0;
        while is_known && !stop.load(Ordering::Relaxed) {
            let result = carrier.listen(service, &token, &mut next);
            let is_quiet = result.as_ref().map_or(true, Vec::is_empty);
            if inbox.send(Message::Heard { token: token.clone(), result }).is_err() {
                return;
            }
            if is_quiet {
                thread::sleep(rest);
            }
        }
    }
}
