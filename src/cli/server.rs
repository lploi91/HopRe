//! Dịch vụ: đo suốt ngày đêm, và làm theo các lệnh gửi tới qua socket.
//!
//! Mỗi yêu cầu và mỗi câu trả lời là một dòng JSON. Lệnh thường gửi nguyên các tham số người dùng đã gõ; việc nối bot
//! thì hỏi đáp nhiều lượt trên cùng một kết nối.

use super::args::{self, BotAct, Command, Level, Setting};
use super::table::{Paint, plain};
use super::view;
use crate::NAME;
use crate::alert::{Limit, Rules};
use crate::format::capitalized;
use crate::health::handle;
use crate::history::{Pick, compare};
use crate::home::{Home, cli_data_dir};
use crate::lang::{Lang, lang, set_lang, with_lang};
use crate::model::{Millis, Port, now_ms};
use crate::monitor::{Delivery, LiveNetwork, Monitor, Network, State, Step, Target};
use crate::net::resolve::{Family, host_from_input};
use crate::report::{self, Source, page, table};
use crate::route::Route;
use crate::send::{Carrier, Channel, LiveCarrier, Service};
use crate::store::Store;
use crate::{tr, trf};
use nix::sys::signal::{SigSet, Signal};
use serde_json::{Value, json};
use std::fs::{self, File, Permissions};
use std::io::{self, BufRead, BufReader, ErrorKind, Read, Seek, Write};
use std::ops::Range;
use std::os::unix::fs::PermissionsExt;
use std::os::unix::net::{UnixListener, UnixStream};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Mutex, PoisonError, RwLock};
use std::thread;
use std::time::{Duration, Instant};

pub const SOCKET: &str = "hopre.sock";
/// Yêu cầu dài nhất, kể cả khi thêm nhiều đích cùng lúc.
const LONGEST: u64 = 256 * 1024;
/// Bên kia im lặng chừng này thì thôi.
const PATIENCE: Duration = Duration::from_secs(20);
/// Hỏi địa chỉ của một tên máy lâu nhất chừng này.
const LOOKUP: Duration = Duration::from_secs(30);

pub struct Desk {
    /// `None` là đang tắt.
    monitor: RwLock<Option<Monitor>>,
    history: PathBuf,
    /// Lời báo lỗi khi thêm đích chỉ có một chỗ, nên mỗi lúc chỉ thêm một đích.
    adding: Mutex<()>,
}

/// Chạy cho tới khi bị dừng.
pub fn run(data: Option<PathBuf>, socket: Option<PathBuf>) -> Result<(), String> {
    // Phải chặn trước khi có luồng nào, để mọi luồng đều chặn và chỉ chỗ đợi bên dưới nhận được.
    let mut signals = SigSet::empty();
    [Signal::SIGTERM, Signal::SIGINT, Signal::SIGHUP].into_iter().for_each(|signal| signals.add(signal));
    signals.thread_block().map_err(|error| trf!("Không chờ được tín hiệu dừng: {error}", "Cannot wait for the stop signal: {error}"))?;

    let data = data.or_else(cli_data_dir).ok_or(tr!(
        "Không biết thư mục home ở đâu. Hãy nêu thư mục dữ liệu bằng --data.",
        "The home folder is unknown. Give the data folder with --data."
    ))?;
    set_lang(Lang::saved(&data).unwrap_or_default());
    let home = Home::claim(
        &data,
        tr!("Một hopre-cli khác đang chạy với thư mục dữ liệu này.", "Another hopre-cli is already running with this data folder."),
    )?;
    let socket = socket.unwrap_or_else(|| data.join(SOCKET));
    let desk = Desk::start(&home.history, Arc::new(LiveNetwork), Arc::new(LiveCarrier::default()))?;
    desk.serve(&socket)?;
    let count = desk.with(|monitor| monitor.state().targets.len())?;
    let _ = writeln!(
        io::stdout(),
        "{}",
        trf!(
            "{NAME} {} đang chạy, theo dõi {count} đích. Dữ liệu ở {}",
            "{NAME} {} is running, targets: {count}. Data is in {}",
            env!("CARGO_PKG_VERSION"),
            data.display()
        )
    );
    signals.wait().map_err(|error| trf!("Không chờ được tín hiệu dừng: {error}", "Cannot wait for the stop signal: {error}"))?;
    let _ = fs::remove_file(&socket);
    desk.stop();
    let _ = writeln!(io::stdout(), "{}", trf!("{NAME} đã dừng.", "{NAME} has stopped."));
    Ok(())
}

impl Desk {
    pub fn start(history: &Path, network: Arc<dyn Network>, carrier: Arc<dyn Carrier>) -> Result<Arc<Self>, String> {
        let monitor = Monitor::start(history, network, carrier, || ())
            .map_err(|error| trf!("Không mở được lịch sử đo {}: {error:#}", "Cannot open the history {}: {error:#}", history.display()))?;
        // Không có màn hình nào để hiện thông báo.
        monitor.set_channel(Channel::Desktop, false);
        monitor.sync();
        Ok(Arc::new(Self { monitor: RwLock::new(Some(monitor)), history: history.to_owned(), adding: Mutex::default() }))
    }

    /// Nhận lệnh qua `socket`, ở các luồng riêng.
    pub fn serve(self: &Arc<Self>, socket: &Path) -> Result<(), String> {
        let broken = |error: io::Error| trf!("Không tạo được socket {}: {error}", "Cannot create the socket {}: {error}", socket.display());
        // Thư mục dữ liệu đã khoá được, nên socket còn lại là của lần chạy trước.
        match fs::remove_file(socket) {
            Err(error) if error.kind() != ErrorKind::NotFound => return Err(broken(error)),
            _ => {}
        }
        let listener = UnixListener::bind(socket).map_err(broken)?;
        // Chủ và nhóm của dịch vụ thì được ra lệnh, người khác thì không.
        fs::set_permissions(socket, Permissions::from_mode(0o660)).map_err(broken)?;
        let desk = self.clone();
        thread::spawn(move || {
            for stream in listener.incoming() {
                let Ok(stream) = stream else {
                    // Hết chỗ mở tệp chẳng hạn. Đợi một chút, đừng quay vòng.
                    thread::sleep(Duration::from_millis(200));
                    continue;
                };
                let desk = desk.clone();
                thread::spawn(move || _ = desk.answer(stream));
            }
        });
        Ok(())
    }

    /// Ghi nốt số đo xuống đĩa rồi dừng.
    pub fn stop(&self) {
        drop(self.monitor.write().unwrap_or_else(PoisonError::into_inner).take());
    }

    fn with<T>(&self, act: impl FnOnce(&Monitor) -> T) -> Result<T, String> {
        let monitor = self.monitor.read().unwrap_or_else(PoisonError::into_inner);
        monitor.as_ref().map(act).ok_or(trf!("{NAME} đang dừng.", "{NAME} is stopping."))
    }

    /// Đợi tới khi `ready` cho kết quả. Hết `patience` thì `None`.
    fn wait<T>(&self, patience: Duration, ready: impl Fn(&State) -> Option<T>) -> Result<Option<T>, String> {
        let deadline = Instant::now() + patience;
        loop {
            let found = self.with(|monitor| ready(&monitor.state()))?;
            if found.is_some() || Instant::now() >= deadline {
                return Ok(found);
            }
            thread::sleep(Duration::from_millis(50));
        }
    }

    fn answer(&self, stream: UnixStream) -> io::Result<()> {
        stream.set_read_timeout(Some(PATIENCE))?;
        stream.set_write_timeout(Some(PATIENCE))?;
        let mut out = stream.try_clone()?;
        let mut requests = BufReader::new(stream);
        let Some(request) = read(&mut requests)? else { return Ok(()) };
        if let Some(pair) = request.get("pair") {
            return self.pair(pair, &mut requests, &mut out);
        }
        let words =
            request["args"].as_array().map(|words| words.iter().filter_map(|word| word.as_str().map(str::to_owned)).collect::<Vec<_>>());
        let paint =
            Paint { has_colour: request["color"].as_bool().unwrap_or(false), width: request["width"].as_u64().map(|width| width as usize) };
        let done = args::parse(&words.unwrap_or_default()).and_then(|command| self.execute(command, paint, &mut out));
        let (ok, text) = match done {
            Ok(text) => (true, text),
            Err(reason) => (false, format!("{reason}\n")),
        };
        tell(&mut out, &json!({ "ok": ok, "text": text }))
    }

    /// Làm một lệnh. `out` chỉ dùng để gửi tệp; lời đáp thì trả về.
    fn execute(&self, command: Command, paint: Paint, out: &mut UnixStream) -> Result<String, String> {
        let now = now_ms();
        match command {
            Command::Add { hosts, family } => self.add(&hosts, family),
            Command::List => self.with(|monitor| view::list(&monitor.state(), now, paint)),
            Command::Show { host } => self.on(&host, |state, target| view::target(state, target, now, paint)),
            Command::Events { most } => self.with(|monitor| view::events(&monitor.state(), most, now, paint)),
            Command::Bots => self.with(|monitor| view::bots(&monitor.state(), now, paint)),
            Command::Remove { hosts, .. } => self.each(&hosts, tr!("Đã xoá", "Removed"), |monitor, id| monitor.remove(id)),
            Command::Pause { hosts, on } => {
                self.each(&hosts, if on { tr!("Đã tạm dừng", "Paused") } else { tr!("Đo tiếp", "Resumed") }, |monitor, id| {
                    monitor.set_paused(id, on)
                })
            }
            Command::Interval { host, ms } => {
                self.each(&[host], tr!("Đã đổi nhịp đo của", "Changed the interval of"), |monitor, id| {
                    monitor.set_interval(id, ms)
                })
            }
            Command::Alert { host, setting } => {
                let id = self.on(&host, |_, target| target.row.id)?;
                if let Some(setting) = setting {
                    let rules = self.on(&host, |_, target| target.rules)?;
                    self.with(|monitor| {
                        apply(monitor, id, rules, setting);
                        monitor.sync();
                    })?;
                }
                self.on_id(id, |_, target| view::rules(target, paint))
            }
            Command::Changes { host, nth } => self.changes(&host, nth, paint),
            Command::Bot { act, service } => self.bot(act, service, paint),
            Command::Lang { lang } => self.speak(lang),
            Command::Report { hosts, period, is_table, lang: chosen, .. } => {
                let range = period.range(now)?;
                with_lang(chosen.unwrap_or_else(lang), || self.report(&hosts, &range, is_table, now, out))
            }
            Command::Help | Command::Version | Command::Run { .. } | Command::Watch { .. } => {
                Err(tr!("Dịch vụ không làm lệnh này.", "The service does not run this command.").into())
            }
        }
    }

    /// Xem đích mà người dùng gọi là `name`.
    fn on<T>(&self, name: &str, look: impl FnOnce(&State, &Target) -> T) -> Result<T, String> {
        self.with(|monitor| {
            let state = monitor.state();
            find(&state, name).map(|target| look(&state, target))
        })?
    }

    fn on_id<T>(&self, id: i64, look: impl FnOnce(&State, &Target) -> T) -> Result<T, String> {
        self.with(|monitor| {
            let state = monitor.state();
            state.target(id).map(|target| look(&state, target))
        })?
        .ok_or(tr!("Đích này vừa bị xoá.", "This target has just been removed.").into())
    }

    /// Làm cùng một việc với nhiều đích. Có đích nào sai tên thì không làm gì cả.
    fn each(&self, hosts: &[String], done: &str, act: impl Fn(&Monitor, i64)) -> Result<String, String> {
        let mut chosen = Vec::new();
        for host in hosts {
            let found = self.on(host, |_, target| (target.row.id, plain(&target.row.name())))?;
            if !chosen.contains(&found) {
                chosen.push(found);
            }
        }
        self.with(|monitor| {
            chosen.iter().for_each(|(id, _)| act(monitor, *id));
            monitor.sync();
        })?;
        Ok(chosen.iter().map(|(_, name)| format!("{done} {name}.\n")).collect())
    }

    fn add(&self, hosts: &[String], family: Family) -> Result<String, String> {
        let _one_at_a_time = self.adding.lock().unwrap_or_else(PoisonError::into_inner);
        let (mut told, mut problems) = (String::new(), String::new());
        for input in hosts {
            let host = match host_from_input(input) {
                Ok(host) => host,
                Err(reason) => {
                    problems += &format!("{}: {reason}\n", plain(input));
                    continue;
                }
            };
            let known: Vec<i64> = self.with(|monitor| {
                let known = monitor.state().targets.iter().map(|target| target.row.id).collect();
                monitor.add(input, family);
                monitor.sync();
                known
            })?;
            let is_found = self.wait(LOOKUP, |state| (!state.adding.contains(&host)).then_some(()))?.is_some();
            // Tên vừa rời khỏi danh sách đang hỏi, còn đích thì được thêm ngay sau đó, trong cùng một việc.
            self.with(Monitor::sync)?;
            self.with(|monitor| {
                let state = monitor.state();
                state.targets.iter().filter(|target| !known.contains(&target.row.id)).for_each(|target| told += &view::added(target));
                match &state.add_error {
                    _ if !is_found => {
                        problems += &trf!(
                            "Chưa hỏi được địa chỉ của “{host}”. HopRe vẫn đang hỏi, lát nữa xem lại bằng: hopre-cli list\n",
                            "The address of “{host}” is not known yet. HopRe is still asking, check again later with: hopre-cli list\n"
                        )
                    }
                    Some(reason) => problems += &format!("{}\n", plain(reason)),
                    None => {}
                }
            })?;
        }
        if problems.is_empty() { Ok(told) } else { Err((told + &problems).trim_end().to_owned()) }
    }

    fn changes(&self, host: &str, nth: usize, paint: Paint) -> Result<String, String> {
        let (id, change) = self.on(host, |_, target| (target.row.id, view::change(target, nth)))?;
        let Some(change) = change else {
            return match nth {
                1 => Ok(tr!("Chưa thấy đổi đường.\n", "No route changes seen yet.\n").into()),
                _ => Err(trf!("Không có lần đổi đường thứ {nth}.", "There is no route change number {nth}.")),
            };
        };
        let store = self.store()?;
        let comparison = compare(&store, id, Pick::Change(change))
            .map_err(|error| trf!("Không đọc được lịch sử: {error:#}", "Cannot read the history: {error:#}"))?;
        let comparison = comparison.ok_or(tr!("Chưa đủ số đo để so sánh.", "Not enough measurements to compare yet."))?;
        self.name(&[&comparison.a.route, &comparison.b.route])?;
        self.on_id(id, |state, target| view::route_changes(target, nth, &comparison, &state.names, now_ms(), paint))
    }

    /// Hỏi tên các router của những đường cũ, và đợi một chút cho có câu trả lời.
    fn name(&self, routes: &[&Route]) -> Result<(), String> {
        let addresses: Vec<_> = routes.iter().flat_map(|route| &route.hops).filter_map(|hop| hop.addr).collect();
        let is_known = |state: &State| addresses.iter().all(|addr| state.names.contains_key(addr));
        if !self.with(|monitor| is_known(&monitor.state()))? {
            self.with(|monitor| routes.iter().for_each(|route| monitor.ask_names(route)))?;
            // Router không có tên thì không có lời đáp nào để đợi.
            let is_named = |state: &State| addresses.iter().all(|addr| state.names.get(addr).is_some_and(Option::is_some));
            self.wait(Duration::from_millis(1500), |state| is_named(state).then_some(()))?;
        }
        Ok(())
    }

    /// Đổi tiếng của các lệnh, tin nhắn và báo cáo, rồi nhớ lại.
    fn speak(&self, chosen: Option<Lang>) -> Result<String, String> {
        if let Some(chosen) = chosen {
            let folder = self.history.parent().unwrap_or(Path::new("."));
            chosen.save(folder).map_err(|error| trf!("Không ghi được vào {}: {error}", "Cannot write to {}: {error}", folder.display()))?;
            set_lang(chosen);
        }
        Ok(tr!("Đang dùng tiếng Việt. For English: hopre-cli lang en\n", "Using English. Dùng tiếng Việt: hopre-cli lang vi\n").into())
    }

    fn store(&self) -> Result<Store, String> {
        Store::open(&self.history).map_err(|error| trf!("Không đọc được lịch sử: {error:#}", "Cannot read the history: {error:#}"))
    }

    fn bot(&self, act: BotAct, service: Service, paint: Paint) -> Result<String, String> {
        let channel = Channel::Bot(service);
        if self.with(|monitor| monitor.state().outlet(channel).link.is_none())? {
            return Err(trf!(
                "Chưa nối {service}. Nối bằng: hopre-cli bot link {}",
                "{service} is not connected. Connect it with: hopre-cli bot link {}",
                service.code()
            ));
        }
        self.with(|monitor| {
            match act {
                BotAct::Switch(on) => monitor.set_channel(channel, on),
                BotAct::Unlink => monitor.unlink(service),
                BotAct::Test => monitor.try_channel(channel),
                BotAct::Link => {}
            }
            monitor.sync();
        })?;
        if act == BotAct::Test {
            let settled = |state: &State| state.outlet(channel).latest.clone().filter(|latest| *latest != Delivery::Trying);
            return match self.wait(Duration::from_secs(45), settled)? {
                Some(Delivery::Failed { reason, .. }) => Err(trf!("Chưa gửi được: {}.", "Not sent: {}.", plain(&reason))),
                Some(_) => Ok(trf!("Đã gửi tin thử. Mở {service} để xem.\n", "Test message sent. Open {service} to see it.\n")),
                None => Err(trf!("{service} chưa trả lời.", "{service} has not answered yet.")),
            };
        }
        self.with(|monitor| view::bots(&monitor.state(), now_ms(), paint))
    }

    fn report(&self, hosts: &[String], range: &Range<Millis>, is_table: bool, now: Millis, out: &mut UnixStream) -> Result<String, String> {
        let source = |state: &State, target: &Target| Source {
            row: target.row.clone(),
            routes: target.routes.clone(),
            rules: target.rules,
            names: state.names.clone(),
            graphs: vec![None],
            shows_changes: true,
        };
        let sources = if hosts.is_empty() {
            self.with(|monitor| {
                let state = monitor.state();
                state.targets.iter().map(|target| source(&state, target)).collect()
            })?
        } else {
            hosts.iter().map(|host| self.on(host, source)).collect::<Result<Vec<_>, _>>()?
        };
        if sources.is_empty() {
            return Err(tr!(
                "Chưa theo dõi đích nào nên chưa có gì để báo cáo.",
                "No targets are monitored, so there is nothing to report."
            )
            .into());
        }
        let store = self.store()?;
        let period = report::file_name(range);
        let broken = |error: anyhow::Error| trf!("Không lập được báo cáo: {error:#}", "Cannot make the report: {error:#}");
        let unsent = |error: io::Error| trf!("Không gửi được báo cáo: {error}", "Cannot send the report: {error}");
        if is_table {
            for source in &sources {
                let mut file = self.scratch().map_err(unsent)?;
                table::write(&store, source, range, &mut file).map_err(broken)?;
                let size = file.metadata().map_err(unsent)?.len();
                file.rewind().map_err(unsent)?;
                hand_over(out, &format!("{} {period}", source.row.name()), "csv", size, &mut file).map_err(unsent)?;
            }
        } else {
            let page = page::write(&store, &sources, range, now).map_err(broken)?;
            let name = match &sources[..] {
                [only] => only.row.name(),
                many => trf!("Báo cáo {} đích", "Report for {} targets", many.len()),
            };
            hand_over(out, &format!("{name} {period}"), "html", page.len() as u64, &mut page.as_bytes()).map_err(unsent)?;
        }
        Ok(String::new())
    }

    /// Tệp tạm, tự biến mất khi đóng. Bảng số của một tháng có thể quá lớn để giữ trong bộ nhớ.
    fn scratch(&self) -> io::Result<File> {
        static COUNT: AtomicU64 = AtomicU64::new(0);
        let name = format!("tam-{}-{}", std::process::id(), COUNT.fetch_add(1, Ordering::Relaxed));
        let path = self.history.with_file_name(name);
        let file = File::options().read(true).write(true).create(true).truncate(true).open(&path)?;
        fs::remove_file(&path)?;
        Ok(file)
    }

    /// Nối bot: bên kia gửi mã, rồi hỏi liên tục xem tới đâu, và chọn người nhận. Bên kia bỏ đi thì thôi nối.
    fn pair(&self, start: &Value, requests: &mut impl BufRead, out: &mut UnixStream) -> io::Result<()> {
        let Some(service) = Service::ALL.into_iter().find(|service| Some(service.code()) == start["service"].as_str()) else {
            return Ok(());
        };
        let begun = self.with(|monitor| {
            monitor.pair(service, start["token"].as_str().unwrap_or_default());
            monitor.sync();
        });
        let mut result = begun.map_err(io::Error::other);
        while result.is_ok() {
            result = self.pair_status(service).map_err(io::Error::other).and_then(|status| tell(out, &status));
            match read(requests) {
                Ok(Some(next)) => {
                    let chosen = next["accept"].as_u64().map(|index| index as usize);
                    let _ = self.with(|monitor| {
                        let contact = chosen.and_then(|index| monitor.state().pairing.as_ref()?.heard.get(index).cloned());
                        if let Some(contact) = contact {
                            monitor.accept(contact);
                            monitor.sync();
                        }
                    });
                }
                _ => break,
            }
        }
        let _ = self.with(Monitor::stop_pairing);
        result
    }

    fn pair_status(&self, service: Service) -> Result<Value, String> {
        self.with(|monitor| {
            let state = monitor.state();
            let Some(pairing) = state.pairing.as_ref().filter(|pairing| pairing.service == service) else {
                return json!({ "step": "gone" });
            };
            let step = match pairing.step {
                Step::Token => "token",
                Step::Checking => "checking",
                Step::Listening => "listening",
                Step::Greeting => "greeting",
                Step::Done => "done",
            };
            let heard: Vec<_> = pairing.heard.iter().map(|contact| plain(&contact.name)).collect();
            let reason = |reason: &Option<String>| reason.as_deref().map(|reason| capitalized(&plain(reason)));
            json!({
                "step": step,
                "bot": plain(&handle(service, &pairing.bot)),
                "heard": heard,
                "problem": reason(&pairing.problem),
                "unsent": reason(&pairing.unsent),
            })
        })
    }
}

/// Đích mà người dùng gọi là `name`: tên máy, địa chỉ, hoặc đúng tên trong danh sách.
fn find<'a>(state: &'a State, name: &str) -> Result<&'a Target, String> {
    let host = host_from_input(name).unwrap_or_else(|_| name.to_owned());
    let is_named = |target: &&Target| target.row.host == host || target.row.addr.to_string() == host;
    let found: Vec<_> = state.targets.iter().filter(is_named).collect();
    match found[..] {
        [only] => Ok(only),
        [] => Err(trf!(
            "Không theo dõi đích nào tên “{}”. Xem các đích bằng: hopre-cli list",
            "No monitored target is called “{}”. See the targets with: hopre-cli list",
            plain(name)
        )),
        _ => {
            let addresses: Vec<_> = found.iter().map(|target| target.row.addr.to_string()).collect();
            Err(trf!(
                "“{host}” đang được đo qua nhiều địa chỉ. Hãy nêu rõ địa chỉ: {}",
                "“{host}” is measured through several addresses. Say which address: {}",
                addresses.join(", ")
            ))
        }
    }
}

fn apply(monitor: &Monitor, id: i64, rules: Rules, setting: Setting) {
    let level = |limit: Limit, level: Level| match level {
        Level::Switch(on) => Limit { on, ..limit },
        Level::At(value) => Limit { on: true, value },
    };
    let rules = match setting {
        Setting::Down(down) => Rules { down, ..rules },
        Setting::Route(route) => Rules { route, ..rules },
        Setting::Slow(slow) => Rules { slow: level(rules.slow, slow), ..rules },
        Setting::Loss(loss) => Rules { loss: level(rules.loss, loss), ..rules },
        Setting::Port(port, on) => return set_port(monitor, id, port, on),
    };
    monitor.set_rules(id, rules);
}

fn set_port(monitor: &Monitor, id: i64, port: Port, on: bool) {
    if on { monitor.add_port(id, port) } else { monitor.remove_port(id, port) }
}

/// Đọc một yêu cầu. `None` là bên kia đã xong.
fn read(requests: &mut impl BufRead) -> io::Result<Option<Value>> {
    let mut line = String::new();
    if requests.take(LONGEST).read_line(&mut line)? == 0 {
        return Ok(None);
    }
    serde_json::from_str(&line).map(Some).map_err(io::Error::from)
}

fn tell(out: &mut UnixStream, reply: &Value) -> io::Result<()> {
    out.write_all(format!("{reply}\n").as_bytes())
}

/// Gửi một tệp: một dòng nói về nó, rồi tới nội dung.
fn hand_over(out: &mut UnixStream, name: &str, ending: &str, size: u64, content: &mut impl Read) -> io::Result<()> {
    tell(out, &json!({ "file": name, "ending": ending, "size": size }))?;
    io::copy(content, out).map(drop)
}

#[cfg(test)]
mod tests;
