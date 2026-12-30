//! Luồng gom: nhận kết quả đo, phát hiện đổi đường, ghi xuống đĩa và cập nhật trạng thái cho giao diện.

use crate::alert::watch::Watch;
use crate::alert::{EventRow, Log, News, Rules, Topic};
use crate::model::{HopResult, Millis, Port, ReplyKind, Round, now_ms};
use crate::net::port::Outcome;
use crate::net::prober::Report;
use crate::net::resolve::{self, Family};
use crate::net::{self, Control, port};
use crate::route::Route;
use crate::route::diff::{align, difference};
use crate::route::tracker::{Observed, Tracker};
use crate::send::queue::Tempo;
use crate::send::{Address, Carrier, Channel, Contact, Failure, Service, Token};
use crate::stats::MINUTE;
use crate::store::{RouteRow, Store, TargetRow};
use crate::{tr, trf};
use anyhow::Result;
use std::collections::{BTreeMap, HashMap, HashSet, VecDeque};
use std::io;
use std::net::IpAddr;
use std::path::Path;
use std::sync::mpsc::{Receiver, RecvTimeoutError, Sender, channel};
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};
use std::thread::{self, JoinHandle};
use std::time::{Duration, Instant};

mod alerts;
mod ports;
mod send;
#[cfg(test)]
mod tests;

use ports::PortProbe;
pub use ports::PortState;
use send::Desk;
pub use send::{Delivery, Link, Outlet, Pairing, Step};

/// Mọi thứ cần tới mạng, tách ra để kiểm thử không phải dùng mạng thật.
pub trait Network: Send + Sync + 'static {
    fn probe(&self, target: IpAddr, control: &Control, report: &mut dyn FnMut(Report)) -> io::Result<()>;
    fn lookup(&self, host: &str) -> Result<Vec<IpAddr>, String>;
    /// `Err` là chưa hỏi được, khác với `Ok(None)` là địa chỉ này không có tên.
    fn name_of(&self, addr: IpAddr) -> io::Result<Option<String>>;
    /// Thử một cổng, một lần.
    fn check(&self, addr: IpAddr, port: Port) -> Outcome;
}

pub struct LiveNetwork;

impl Network for LiveNetwork {
    fn probe(&self, target: IpAddr, control: &Control, report: &mut dyn FnMut(Report)) -> io::Result<()> {
        net::probe(target, control, report)
    }
    fn lookup(&self, host: &str) -> Result<Vec<IpAddr>, String> {
        resolve::lookup(host)
    }
    fn name_of(&self, addr: IpAddr) -> io::Result<Option<String>> {
        resolve::name_of(addr)
    }
    fn check(&self, addr: IpAddr, port: Port) -> Outcome {
        port::check(addr, port, port::PATIENCE)
    }
}

#[derive(Default)]
pub struct State {
    pub targets: Vec<Target>,
    /// Tên theo DNS ngược. `None` là chưa có hoặc không có tên.
    pub names: HashMap<IpAddr, Option<String>>,
    /// Các tên máy đang được phân giải để thêm vào danh sách.
    pub adding: Vec<String>,
    /// Vì sao lần thêm đích gần nhất không thành.
    pub add_error: Option<String>,
    pub disk_error: Option<String>,
    /// Những lựa chọn được nhớ từ lần mở trước.
    pub settings: HashMap<String, String>,
    /// Những sự việc gần đây.
    pub events: Log,
    /// Các nơi nhận tin, theo thứ tự của [`Channel::ALL`].
    pub outlets: [Outlet; 3],
    /// Bot đang được nối.
    pub pairing: Option<Pairing>,
    /// Vì sao không đọc hay không lưu được các nơi nhận.
    pub book_error: Option<String>,
}

pub struct Target {
    pub row: TargetRow,
    /// Các vòng đo gần đây, cũ trước.
    pub recent: VecDeque<Arc<Round>>,
    /// Các đường đã đi, cũ trước. Phần tử cuối là đường hiện tại.
    pub routes: Vec<RouteRow>,
    pub rules: Rules,
    /// Các cổng cần canh, xếp theo thứ tự.
    pub ports: Vec<PortState>,
    /// Vì sao máy này không gửi được gói.
    pub problem: Option<String>,
}

impl State {
    pub fn target(&self, id: i64) -> Option<&Target> {
        self.targets.iter().find(|target| target.row.id == id)
    }

    fn target_mut(&mut self, id: i64) -> Option<&mut Target> {
        self.targets.iter_mut().find(|target| target.row.id == id)
    }

    /// Số sự việc đang xảy ra mà người dùng muốn được báo.
    pub fn troubles(&self) -> usize {
        let wanted = |event: &&EventRow| self.target(event.target).is_some_and(|target| target.rules.wants(event.topic));
        self.events.iter().filter(|event| event.last.is_none()).filter(wanted).count()
    }
}

impl Target {
    /// Lần chuyển sang đường có mã `route` thì khác đường ngay trước đó ở đâu.
    pub fn change(&self, route: i64) -> Option<String> {
        let pair = self.routes.windows(2).find(|pair| pair[1].id == route)?;
        let (old, new) = (&pair[0].route, &pair[1].route);
        Some(difference(old, new, &align(old, new)))
    }
}

/// Bộ nhớ giữ chừng này số đo gần nhất để vẽ ngay, không phải đọc đĩa.
pub const RECENT: Millis = 65 * 60 * 1000;
/// Số đo chi tiết giữ trên đĩa trong chừng này.
pub const KEEP: Millis = 7 * 24 * 60 * 60 * 1000;
/// Bản tóm tắt theo phút giữ 13 tháng, để so được với cùng tháng này năm trước.
pub const KEEP_MINUTES: Millis = 396 * 24 * 60 * 60 * 1000;
pub const DEFAULT_INTERVAL_MS: u32 = 2500;

/// Gom nhiều vòng rồi mới ghi, để không ghi đĩa liên tục cả ngày.
const FLUSH_EVERY: Duration = Duration::from_secs(10);
const PRUNE_EVERY: Duration = Duration::from_secs(60 * 60);
/// Khi đĩa hỏng, số vòng chưa ghi được giữ lại nhiều nhất chừng này.
const MOST_PENDING: usize = 100_000;
/// Các đích bắt đầu lệch nhau, để không dồn gói vào router đầu tiên cùng một lúc.
const STAGGER: Duration = Duration::from_millis(150);
/// Hỏi tên có thể mất nhiều giây, nên hỏi song song.
const NAME_THREADS: usize = 4;

/// Việc gì thì bao lâu sau thử lại.
#[derive(Clone, Copy)]
struct Pace {
    /// Hỏi lại tên của các địa chỉ chưa hỏi được.
    names: Duration,
    /// Mở lại socket.
    socket: Duration,
    /// Thử lại một cổng, tính từ lúc bắt đầu lần thử trước.
    port: Duration,
    /// Thử lại một cổng vừa hỏng mà chưa chắc là hỏng thật.
    suspect: Duration,
    /// Nhịp gửi tin của Zalo và Telegram, và của thông báo trên màn hình.
    chat: Tempo,
    desktop: Tempo,
    /// Hỏi tiếp xem có ai nhắn cho bot không.
    listen: Duration,
}

const PACE: Pace = Pace {
    names: Duration::from_secs(30),
    socket: Duration::from_secs(2),
    port: Duration::from_secs(10),
    suspect: Duration::from_millis(2500),
    chat: Tempo::CHAT,
    desktop: Tempo::DESKTOP,
    listen: Duration::from_secs(1),
};

enum Message {
    Measured {
        id: i64,
        run: u64,
        report: Report,
    },
    Failed {
        id: i64,
        run: u64,
        error: io::Error,
    },
    Checked {
        id: i64,
        run: u64,
        at: Millis,
        outcome: Outcome,
    },
    Add(String, Family),
    Found {
        host: String,
        family: Family,
        result: Result<Vec<IpAddr>, String>,
    },
    Refreshed {
        id: i64,
        addresses: Vec<IpAddr>,
    },
    Remove(i64),
    SetInterval(i64, u32),
    SetPaused(i64, bool),
    SetRules(i64, Rules),
    AddPort(i64, Port),
    RemovePort(i64, Port),
    Remember(&'static str, String),
    SetChannel(Channel, bool),
    /// Gửi thử một tin.
    Try(Channel),
    Tried {
        channel: Channel,
        to: Address,
        result: Result<(), Failure>,
    },
    Delivered {
        channel: Channel,
        flight: u64,
        result: Result<(), Failure>,
    },
    /// Nối bot có mã nằm trong đoạn này.
    Pair(Service, String),
    /// Máy chủ cho biết tên của bot đang được nối.
    Introduced {
        token: Token,
        result: Result<String, Failure>,
    },
    /// Những ai vừa nhắn cho bot đang được nối.
    Heard {
        token: Token,
        result: Result<Vec<Contact>, Failure>,
    },
    Accept(Contact),
    Greeted {
        token: Token,
        contact: Contact,
        result: Result<(), Failure>,
    },
    StopPairing,
    Unlink(Service),
    AskNames(Route),
    /// Báo lại khi đã làm xong mọi việc được giao trước đó.
    Sync(Sender<()>),
    Named(IpAddr, String),
    /// Chưa hỏi được tên, thường vì mất mạng.
    NotAnswered(IpAddr),
    Stop,
}

pub struct Monitor {
    inbox: Sender<Message>,
    state: Arc<Mutex<State>>,
    collector: Option<JoinHandle<()>>,
}

impl Monitor {
    /// `wake` được gọi mỗi khi có gì đó mới để hiển thị.
    pub fn start(path: &Path, network: Arc<dyn Network>, carrier: Arc<dyn Carrier>, wake: impl Fn() + Send + 'static) -> Result<Self> {
        Self::paced(path, network, carrier, wake, PACE)
    }

    fn paced(
        path: &Path,
        network: Arc<dyn Network>,
        carrier: Arc<dyn Carrier>,
        wake: impl Fn() + Send + 'static,
        pace: Pace,
    ) -> Result<Self> {
        let store = Store::open(path)?;
        store.cut_open_events()?;
        let events = Log::new(store.recent_events(alerts::MOST_EVENTS)?, store.last_event()?);
        let mut state = State { settings: store.settings()?, events, ..State::default() };
        for row in store.targets()? {
            let routes = store.routes(row.id)?;
            let mut recent = VecDeque::new();
            store.each_round(row.id, now_ms() - RECENT, Millis::MAX, |round| recent.push_back(Arc::new(round.clone())))?;
            let ports = store.ports(row.id)?.into_iter().map(PortState::new).collect();
            let rules = store.rules(row.id)?;
            state.targets.push(Target { row, recent, routes, rules, ports, problem: None });
        }
        let desk = Desk::open(carrier, path, &store, &pace, &mut state)?;
        let state = Arc::new(Mutex::new(state));
        let (inbox, messages) = channel();
        let collector = Collector {
            store,
            ask_name: spawn_name_threads(&network, &inbox),
            network,
            state: state.clone(),
            inbox: inbox.clone(),
            wake: Box::new(wake),
            probes: HashMap::new(),
            runs: 0,
            pending: Vec::new(),
            touched: HashSet::new(),
            unsaved: BTreeMap::new(),
            unnamed: Vec::new(),
            pace,
            desk,
        };
        let collector = thread::Builder::new().name("gom-du-lieu".into()).spawn(move || collector.run(&messages))?;
        Ok(Self { inbox, state, collector: Some(collector) })
    }

    pub fn state(&self) -> MutexGuard<'_, State> {
        lock(&self.state)
    }

    /// `input` là bất cứ thứ gì người dùng gõ hay dán; kết quả hiện trong [`State`].
    /// `family` chỉ có nghĩa với tên máy, vì địa chỉ thì đã rõ là loại nào.
    pub fn add(&self, input: &str, family: Family) {
        self.send(Message::Add(input.to_owned(), family));
    }
    pub fn remove(&self, id: i64) {
        self.send(Message::Remove(id));
    }
    pub fn set_interval(&self, id: i64, ms: u32) {
        self.send(Message::SetInterval(id, ms));
    }
    pub fn set_paused(&self, id: i64, paused: bool) {
        self.send(Message::SetPaused(id, paused));
    }

    pub fn set_rules(&self, id: i64, rules: Rules) {
        self.send(Message::SetRules(id, rules));
    }

    /// Canh thêm một cổng của đích.
    pub fn add_port(&self, id: i64, port: Port) {
        self.send(Message::AddPort(id, port));
    }
    pub fn remove_port(&self, id: i64, port: Port) {
        self.send(Message::RemovePort(id, port));
    }

    /// Nhớ một lựa chọn cho lần mở sau.
    pub fn remember(&self, name: &'static str, value: String) {
        self.send(Message::Remember(name, value));
    }

    /// Bật hay tắt một nơi nhận tin.
    pub fn set_channel(&self, channel: Channel, on: bool) {
        self.send(Message::SetChannel(channel, on));
    }
    /// Gửi thử một tin. Kết quả hiện trong [`State::outlets`].
    pub fn try_channel(&self, channel: Channel) {
        self.send(Message::Try(channel));
    }

    /// Nối bot có mã nằm trong `text`. Việc nối tới đâu thì hiện trong [`State::pairing`].
    pub fn pair(&self, service: Service, text: &str) {
        self.send(Message::Pair(service, text.to_owned()));
    }
    /// Chọn người nhận, trong số những người đã nhắn cho bot.
    pub fn accept(&self, contact: Contact) {
        self.send(Message::Accept(contact));
    }
    pub fn stop_pairing(&self) {
        self.send(Message::StopPairing);
    }
    /// Quên bot đã nối.
    pub fn unlink(&self, service: Service) {
        self.send(Message::Unlink(service));
    }

    /// Hỏi tên các địa chỉ của một đường cũ. Tên hiện dần trong [`State::names`].
    pub fn ask_names(&self, route: &Route) {
        self.send(Message::AskNames(route.clone()));
    }

    /// Đợi cho mọi yêu cầu đã giao được làm xong. Việc cần tới mạng thì mới chỉ bắt đầu.
    pub fn sync(&self) {
        let (done, wait) = channel();
        self.send(Message::Sync(done));
        let _ = wait.recv();
    }

    fn send(&self, message: Message) {
        // Chỉ hỏng khi luồng gom đã dừng, lúc đó ứng dụng đang đóng.
        let _ = self.inbox.send(message);
    }
}

impl Drop for Monitor {
    fn drop(&mut self) {
        self.send(Message::Stop);
        if let Some(collector) = self.collector.take() {
            let _ = collector.join();
        }
    }
}

fn lock(state: &Mutex<State>) -> MutexGuard<'_, State> {
    state.lock().unwrap_or_else(PoisonError::into_inner)
}

fn spawn_name_threads(network: &Arc<dyn Network>, inbox: &Sender<Message>) -> Sender<IpAddr> {
    let (ask, questions) = channel::<IpAddr>();
    let questions = Arc::new(Mutex::new(questions));
    for _ in 0..NAME_THREADS {
        let (network, inbox, questions) = (network.clone(), inbox.clone(), questions.clone());
        thread::spawn(move || {
            loop {
                let next = questions.lock().unwrap_or_else(PoisonError::into_inner).recv();
                let Ok(addr) = next else { return };
                let _ = match network.name_of(addr) {
                    Ok(Some(name)) => inbox.send(Message::Named(addr, name)),
                    Ok(None) => continue,
                    Err(_) => inbox.send(Message::NotAnswered(addr)),
                };
            }
        });
    }
    ask
}

struct Probe {
    /// Phân biệt với những lần đo trước của cùng một đích, vì kết quả của chúng có thể còn trong hàng đợi.
    run: u64,
    control: Arc<Control>,
    tracker: Tracker,
    /// Đường đầu tiên thấy được sẽ là khởi đầu mới chứ không phải một lần đổi đường.
    fresh: bool,
    watch: Watch,
    ports: Vec<PortProbe>,
}

struct Collector {
    store: Store,
    network: Arc<dyn Network>,
    state: Arc<Mutex<State>>,
    inbox: Sender<Message>,
    ask_name: Sender<IpAddr>,
    wake: Box<dyn Fn() + Send>,
    probes: HashMap<i64, Probe>,
    runs: u64,
    pending: Vec<(i64, Arc<Round>)>,
    /// Các đích có đường hiện tại cần ghi lại.
    touched: HashSet<i64>,
    /// Các sự việc cần ghi, theo mã.
    unsaved: BTreeMap<i64, EventRow>,
    /// Các địa chỉ cần hỏi lại tên.
    unnamed: Vec<IpAddr>,
    pace: Pace,
    desk: Desk,
}

impl Collector {
    fn run(mut self, messages: &Receiver<Message>) {
        let active: Vec<i64> = lock(&self.state).targets.iter().filter(|t| !t.row.paused).map(|t| t.row.id).collect();
        for (index, id) in active.into_iter().enumerate() {
            self.start_probe(id, true, STAGGER * index as u32);
        }
        let known: Vec<_> = lock(&self.state).targets.iter().filter_map(|t| t.routes.last()).map(|r| r.route.clone()).collect();
        known.iter().for_each(|route| self.ask_names(route));
        self.prune();
        let (mut flushed, mut pruned, mut asked) = (Instant::now(), Instant::now(), Instant::now());
        loop {
            let due = self.desk.due().map_or(Duration::MAX, |due| due.saturating_duration_since(Instant::now()));
            let message = match messages.recv_timeout(FLUSH_EVERY.min(self.pace.names).min(due)) {
                Ok(Message::Stop) | Err(RecvTimeoutError::Disconnected) => break,
                Ok(message) => Some(message),
                Err(RecvTimeoutError::Timeout) => None,
            };
            let is_news = message.is_some();
            message.into_iter().for_each(|message| self.handle(message));
            self.dispatch();
            if is_news {
                (self.wake)();
            }
            if flushed.elapsed() >= FLUSH_EVERY {
                self.flush();
                flushed = Instant::now();
            }
            if pruned.elapsed() >= PRUNE_EVERY {
                self.prune();
                pruned = Instant::now();
            }
            if asked.elapsed() >= self.pace.names {
                for addr in self.unnamed.drain(..) {
                    let _ = self.ask_name.send(addr);
                }
                asked = Instant::now();
            }
        }
        self.probes.values().for_each(|probe| probe.control.stop());
        self.flush();
    }

    fn handle(&mut self, message: Message) {
        match message {
            Message::Measured { id, run, report } => self.measured(id, run, report),
            Message::Failed { id, run, error } => {
                if self.probes.get(&id).is_some_and(|probe| probe.run == run) {
                    self.with_target(id, |target| target.problem = Some(explain(&error)));
                }
            }
            Message::Checked { id, run, at, outcome } => self.checked(id, run, at, outcome),
            Message::Add(input, family) => self.add(&input, family),
            Message::Found { host, family, result } => {
                lock(&self.state).adding.retain(|name| *name != host);
                match result {
                    Ok(addresses) if !addresses.is_empty() => {
                        let (chosen, problem) = family.pick(&host, &addresses);
                        lock(&self.state).add_error = problem;
                        chosen.into_iter().for_each(|addr| self.insert(&host, addr));
                    }
                    Ok(_) => {
                        lock(&self.state).add_error = Some(trf!("Không tìm thấy địa chỉ của “{host}”.", "No address found for “{host}”."))
                    }
                    Err(reason) => lock(&self.state).add_error = Some(reason),
                }
            }
            Message::Refreshed { id, addresses } => self.refreshed(id, &addresses),
            Message::Remove(id) => {
                self.stop_probe(id);
                self.pending.retain(|(target, _)| *target != id);
                self.touched.remove(&id);
                self.unsaved.retain(|_, event| event.target != id);
                self.desk.forget(id, None);
                let removed = self.store.remove_target(id);
                self.note_disk(removed);
                let mut state = lock(&self.state);
                state.targets.retain(|target| target.row.id != id);
                state.events.forget(id);
            }
            Message::SetInterval(id, ms) => {
                if let Some(probe) = self.probes.get_mut(&id) {
                    probe.control.set_interval(ms);
                    probe.watch.set_interval(ms.into());
                }
                self.update_row(id, |row| row.interval_ms = ms);
            }
            Message::SetPaused(id, paused) => {
                self.update_row(id, |row| row.paused = paused);
                if paused {
                    self.stop_probe(id);
                    self.with_target(id, |target| target.problem = None);
                } else if !self.probes.contains_key(&id) {
                    self.start_probe(id, true, Duration::ZERO);
                }
            }
            Message::SetRules(id, rules) => self.set_rules(id, rules),
            Message::AddPort(id, port) => self.add_port(id, port),
            Message::RemovePort(id, port) => self.remove_port(id, port),
            Message::Remember(name, value) => {
                let written = self.store.remember(name, &value);
                self.note_disk(written);
                lock(&self.state).settings.insert(name.to_owned(), value);
            }
            Message::SetChannel(channel, on) => self.set_channel(channel, on),
            Message::Try(channel) => self.try_channel(channel),
            Message::Tried { channel, to, result } => self.tried(channel, to, result),
            Message::Delivered { channel, flight, result } => self.delivered(channel, flight, result),
            Message::Pair(service, text) => self.pair(service, &text),
            Message::Introduced { token, result } => self.introduced(&token, result),
            Message::Heard { token, result } => self.heard(&token, result),
            Message::Accept(contact) => self.accept(contact),
            Message::Greeted { token, contact, result } => self.greeted(&token, contact, result),
            Message::StopPairing => self.stop_pairing(),
            Message::Unlink(service) => self.unlink(service),
            Message::AskNames(route) => self.ask_names(&route),
            Message::Sync(done) => _ = done.send(()),
            Message::Named(addr, name) => {
                lock(&self.state).names.insert(addr, Some(name));
            }
            Message::NotAnswered(addr) => self.unnamed.push(addr),
            Message::Stop => {}
        }
    }

    fn measured(&mut self, id: i64, run: u64, report: Report) {
        let Some(probe) = self.probes.get_mut(&id).filter(|probe| probe.run == run) else { return };
        let mut round = report.round;
        if round.destination_rtt().is_none()
            && let Some(route) = probe.tracker.route()
        {
            // Phần đo chỉ ghi tới hop cuối cùng có trả lời. Các hop đã biết nằm sau đó cũng đã được hỏi.
            round.hops.resize(round.hops.len().max(route.hops.len()), HopResult::Lost);
        }
        let round = Arc::new(round);
        let news = probe.watch.round(&round);
        self.desk.settle(id, round.at, |topic| probe.watch.is_fine(topic));
        self.with_target(id, |target| {
            target.problem = report.send_error;
            target.recent.push_back(round.clone());
            while target.recent.front().is_some_and(|first| first.at < round.at - RECENT) {
                target.recent.pop_front();
            }
        });
        self.pending.push((id, round.clone()));
        self.note(id, news);
        self.follow(id, &round);
    }

    /// Xem vòng đo vừa về có cho thấy đường đi đã khác không.
    fn follow(&mut self, id: i64, round: &Round) {
        let Some(probe) = self.probes.get_mut(&id) else { return };
        let mut state = lock(&self.state);
        let Some(target) = state.target_mut(id) else { return };
        let observed = probe.tracker.observe(round);
        let Some(route) = probe.tracker.route() else { return };
        let current = if probe.fresh { None } else { target.routes.last_mut() };
        let (first, baseline) = match (observed, current) {
            (Observed::Changed { at }, Some(old)) => {
                // Khi địa chỉ phụ chiếm dần hop, đường cũ vẫn được tính là còn dùng cho tới lúc chắc chắn.
                old.last = old.last.min(at - 1);
                (at, false)
            }
            (_, None) => (round.at, true),
            (observed, Some(row)) => {
                let answers = |hop: &HopResult| matches!(hop, HopResult::Reply { kind, .. } if *kind != ReplyKind::Unreachable);
                if round.hops.iter().any(answers) && !probe.tracker.is_unsure() {
                    row.last = round.at;
                    self.touched.insert(id);
                }
                if observed == Observed::Refined {
                    row.route = route.clone();
                    let route = route.clone();
                    drop(state);
                    self.ask_names(&route);
                }
                return;
            }
        };
        let route = route.clone();
        let (addr, old) = (target.row.addr, target.routes.last().cloned());
        // Cửa sổ cần khoá này mỗi lần vẽ, nên không giữ nó trong lúc ghi đĩa.
        drop(state);
        let written = match &old {
            Some(old) => self.store.update_route(old.id, old.last, &old.route),
            None => Ok(()),
        };
        let written = written.and_then(|()| self.store.add_route(id, first, round.at, baseline, &route));
        if written.is_ok() {
            probe.fresh = false;
        } else {
            // Coi như chưa thấy đường mới, để vài vòng nữa phát hiện lại và ghi lại.
            probe.tracker = Tracker::new(addr, old.filter(|_| !probe.fresh).map(|old| old.route));
        }
        if let Ok(row_id) = &written {
            let row = RouteRow { id: *row_id, first, last: round.at, baseline, route: route.clone() };
            self.with_target(id, |target| target.routes.push(row));
            if !baseline {
                self.note(id, [News::Happened { topic: Topic::Route, at: first, detail: row_id.to_string() }]);
            }
        }
        self.note_disk(written.map(drop));
        self.ask_names(&route);
        // Ghi ngay để bảng so sánh có số liệu của đường mới.
        self.flush();
    }

    fn add(&mut self, input: &str, family: Family) {
        lock(&self.state).add_error = None;
        let host = match resolve::host_from_input(input) {
            Ok(host) => host,
            Err(reason) => {
                lock(&self.state).add_error = Some(reason);
                return;
            }
        };
        if let Ok(addr) = host.parse() {
            return self.insert(&host, addr);
        }
        lock(&self.state).adding.push(host.clone());
        let (network, inbox) = (self.network.clone(), self.inbox.clone());
        thread::spawn(move || {
            let result = network.lookup(&host);
            let _ = inbox.send(Message::Found { host, family, result });
        });
    }

    fn insert(&mut self, host: &str, addr: IpAddr) {
        match self.store.add_target(host, addr, DEFAULT_INTERVAL_MS) {
            Ok(id) => {
                let row = TargetRow { id, host: host.to_owned(), addr, interval_ms: DEFAULT_INTERVAL_MS, paused: false };
                let (routes, ports, rules) = (Vec::new(), Vec::new(), Rules::default());
                let target = Target { row, recent: VecDeque::new(), routes, rules, ports, problem: None };
                lock(&self.state).targets.push(target);
                self.start_probe(id, false, Duration::ZERO);
            }
            Err(error) => lock(&self.state).add_error = Some(error.to_string()),
        }
    }

    /// `check_name`: hỏi lại DNS xem tên máy có chuyển sang địa chỉ khác từ lần chạy trước không.
    fn start_probe(&mut self, id: i64, check_name: bool, delay: Duration) {
        let state = lock(&self.state);
        let Some(target) = state.target(id) else { return };
        let row = target.row.clone();
        let belongs = |route: &RouteRow| !route.route.reached || route.route.hops.last().and_then(|h| h.addr) == Some(row.addr);
        let baseline = target.routes.last().filter(|route| belongs(route)).map(|route| route.route.clone());
        // Tính cả những đường trước đường hiện tại, miễn là của cùng địa chỉ này.
        let start = target.routes.iter().rposition(|route| route.baseline).unwrap_or(0);
        let answered = baseline.is_some() && target.routes[start..].iter().any(|route| route.route.reached);
        let mut watch = Watch::new(row.interval_ms.into(), answered);
        watch.set_rules(&target.rules);
        drop(state);

        self.runs += 1;
        let run = self.runs;
        let control = Arc::new(Control::new(row.interval_ms));
        let fresh = baseline.is_none();
        let tracker = Tracker::new(row.addr, baseline);
        self.probes.insert(id, Probe { run, control: control.clone(), tracker, fresh, watch, ports: Vec::new() });
        self.watch_ports(id, delay);
        let (network, inbox, reopen_after) = (self.network.clone(), self.inbox.clone(), self.pace.socket);
        thread::spawn(move || {
            thread::sleep(delay);
            let mut report = |report| {
                let _ = inbox.send(Message::Measured { id, run, report });
            };
            while let Err(error) = network.probe(row.addr, &control, &mut report) {
                let _ = inbox.send(Message::Failed { id, run, error });
                thread::sleep(reopen_after);
                if control.is_stopped() {
                    return;
                }
            }
        });

        if check_name && row.host.parse::<IpAddr>().is_err() {
            let (network, inbox) = (self.network.clone(), self.inbox.clone());
            thread::spawn(move || {
                if let Ok(addresses) = network.lookup(&row.host) {
                    let _ = inbox.send(Message::Refreshed { id, addresses });
                }
            });
        }
    }

    fn stop_probe(&mut self, id: i64) {
        if let Some(mut probe) = self.probes.remove(&id) {
            probe.control.stop();
            self.note(id, probe.watch.stop());
            self.leave_ports(id, probe.ports);
        }
    }

    fn refreshed(&mut self, id: i64, addresses: &[IpAddr]) {
        let Some(mut row) = lock(&self.state).target(id).map(|target| target.row.clone()) else { return };
        if addresses.contains(&row.addr) {
            return;
        }
        // Đang đo qua IPv6 thì giữ IPv6, IPv4 cũng vậy. Tên máy chỉ còn địa chỉ loại kia thì cũng giữ nguyên.
        let Some(first) = addresses.iter().find(|addr| addr.is_ipv6() == row.addr.is_ipv6()) else { return };
        row.addr = *first;
        // Hỏng khi địa chỉ mới trùng với một đích khác; khi đó giữ nguyên địa chỉ cũ.
        if self.store.update_target(&row).is_err() {
            return;
        }
        let paused = row.paused;
        self.with_target(id, |target| target.row = row);
        self.stop_probe(id);
        if !paused {
            self.start_probe(id, false, Duration::ZERO);
        }
    }

    fn ask_names(&self, route: &Route) {
        let mut state = lock(&self.state);
        for addr in route.hops.iter().flat_map(|hop| hop.addresses()) {
            state.names.entry(addr).or_insert_with(|| {
                let _ = self.ask_name.send(addr);
                None
            });
        }
    }

    fn with_target(&self, id: i64, change: impl FnOnce(&mut Target)) {
        if let Some(target) = lock(&self.state).target_mut(id) {
            change(target);
        }
    }

    fn update_row(&mut self, id: i64, change: impl FnOnce(&mut TargetRow)) {
        let mut updated = None;
        self.with_target(id, |target| {
            change(&mut target.row);
            updated = Some(target.row.clone());
        });
        if let Some(row) = updated {
            let written = self.store.update_target(&row);
            self.note_disk(written);
        }
    }

    fn flush(&mut self) {
        let written = self.write_pending();
        self.note_disk(written);
        let extra = self.pending.len().saturating_sub(MOST_PENDING);
        self.pending.drain(..extra);
    }

    fn write_pending(&mut self) -> Result<()> {
        if !self.pending.is_empty() {
            self.store.add_rounds(&self.pending)?;
            self.pending.clear();
        }
        let state = lock(&self.state);
        let rows: Vec<RouteRow> = self.touched.iter().filter_map(|id| state.target(*id)?.routes.last().cloned()).collect();
        drop(state);
        for row in rows {
            self.store.update_route(row.id, row.last, &row.route)?;
        }
        self.touched.clear();
        if !self.unsaved.is_empty() {
            self.store.save_events(self.unsaved.values())?;
            self.unsaved.clear();
        }
        Ok(())
    }

    /// Tóm tắt các phút đã qua, rồi mới xoá số đo cũ.
    fn prune(&mut self) {
        self.flush();
        if !self.pending.is_empty() {
            // Đĩa đang hỏng. Tóm tắt lúc này thì những vòng chưa ghi được sẽ thiếu mãi.
            return;
        }
        let now = now_ms();
        // Lùi lại một phút, vì vòng đo vừa bắt đầu phải vài giây sau mới có kết quả.
        let tidied = self.store.summarize(now - MINUTE);
        let tidied = tidied.and_then(|()| self.store.prune(now - KEEP));
        let tidied = tidied.and_then(|()| self.store.prune_minutes(now - KEEP_MINUTES));
        self.note_disk(tidied.and_then(|()| self.store.prune_events(now - KEEP_MINUTES)));
    }

    fn note_disk(&self, result: Result<()>) {
        lock(&self.state).disk_error =
            result.err().map(|error| trf!("Không ghi được lịch sử: {error:#}", "Cannot write the history: {error:#}"));
    }
}

fn explain(error: &io::Error) -> String {
    if cfg!(target_os = "linux") && error.kind() == io::ErrorKind::PermissionDenied {
        tr!(
            "Máy này không cho người dùng thường gửi ping. Chạy lệnh sau, chương trình sẽ tự đo lại: \
         sudo sysctl -w net.ipv4.ping_group_range=\"0 2147483647\"",
            "This computer does not let normal users send pings. Run the command below and the program will resume by itself: \
         sudo sysctl -w net.ipv4.ping_group_range=\"0 2147483647\""
        )
        .into()
    } else {
        trf!("Không đo được: {error}", "Cannot measure: {error}")
    }
}
