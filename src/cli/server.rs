//! Dịch vụ: đo suốt ngày đêm, và làm theo các lệnh gửi tới qua socket.
//!
//! Mỗi yêu cầu và mỗi câu trả lời là một dòng JSON. Lệnh thường gửi nguyên các tham số người dùng đã gõ; việc nối bot
//! thì hỏi đáp nhiều lượt trên cùng một kết nối.

use super::args::{self, BotAct, Command, Level, Period, Setting};
use super::table::{Paint, plain};
use super::view;
use crate::NAME;
use crate::alert::{Limit, Rules};
use crate::format::capitalized;
use crate::health::handle;
use crate::history::{Pick, compare};
use crate::home::{Home, cli_data_dir};
use crate::model::{Port, now_ms};
use crate::monitor::{Delivery, LiveNetwork, Monitor, Network, State, Step, Target};
use crate::net::resolve::{Family, host_from_input};
use crate::report::{self, Source, page, table};
use crate::route::Route;
use crate::send::{Carrier, Channel, LiveCarrier, Service};
use crate::store::Store;
use nix::sys::signal::{SigSet, Signal};
use serde_json::{Value, json};
use std::fs::{self, File, Permissions};
use std::io::{self, BufRead, BufReader, ErrorKind, Read, Seek, Write};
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
    signals.thread_block().map_err(|error| format!("Không chờ được tín hiệu dừng: {error}"))?;

    let data = data.or_else(cli_data_dir).ok_or("Không biết thư mục home ở đâu. Hãy nêu thư mục dữ liệu bằng --data.")?;
    let home = Home::claim(&data, "Một hopre-cli khác đang chạy với thư mục dữ liệu này.")?;
    let socket = socket.unwrap_or_else(|| data.join(SOCKET));
    let desk = Desk::start(&home.history, Arc::new(LiveNetwork), Arc::new(LiveCarrier::default()))?;
    desk.serve(&socket)?;
    let count = desk.with(|monitor| monitor.state().targets.len())?;
    let _ = writeln!(io::stdout(), "{NAME} {} đang chạy, theo dõi {count} đích. Dữ liệu ở {}", env!("CARGO_PKG_VERSION"), data.display());
    signals.wait().map_err(|error| format!("Không chờ được tín hiệu dừng: {error}"))?;
    let _ = fs::remove_file(&socket);
    desk.stop();
    let _ = writeln!(io::stdout(), "{NAME} đã dừng.");
    Ok(())
}

impl Desk {
    pub fn start(history: &Path, network: Arc<dyn Network>, carrier: Arc<dyn Carrier>) -> Result<Arc<Self>, String> {
        let monitor = Monitor::start(history, network, carrier, || ())
            .map_err(|error| format!("Không mở được lịch sử đo {}: {error:#}", history.display()))?;
        // Không có màn hình nào để hiện thông báo.
        monitor.set_channel(Channel::Desktop, false);
        monitor.sync();
        Ok(Arc::new(Self { monitor: RwLock::new(Some(monitor)), history: history.to_owned(), adding: Mutex::default() }))
    }

    /// Nhận lệnh qua `socket`, ở các luồng riêng.
    pub fn serve(self: &Arc<Self>, socket: &Path) -> Result<(), String> {
        let broken = |error: io::Error| format!("Không tạo được socket {}: {error}", socket.display());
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
        monitor.as_ref().map(act).ok_or(format!("{NAME} đang dừng."))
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
            Command::Remove { hosts, .. } => self.each(&hosts, "Đã xoá", |monitor, id| monitor.remove(id)),
            Command::Pause { hosts, on } => {
                self.each(&hosts, if on { "Đã tạm dừng" } else { "Đo tiếp" }, |monitor, id| monitor.set_paused(id, on))
            }
            Command::Interval { host, ms } => {
                self.each(&[host], "Đã đổi nhịp đo của", |monitor, id| monitor.set_interval(id, ms))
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
            Command::Report { hosts, period, is_table, .. } => self.report(&hosts, &period, is_table, out),
            Command::Help | Command::Version | Command::Run { .. } | Command::Watch { .. } => Err("Dịch vụ không làm lệnh này.".into()),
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
        .ok_or("Đích này vừa bị xoá.".into())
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
                        problems +=
                            &format!("Chưa hỏi được địa chỉ của “{host}”. HopRe vẫn đang hỏi, lát nữa xem lại bằng: hopre-cli list\n")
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
                1 => Ok("Chưa thấy đổi đường.\n".into()),
                _ => Err(format!("Không có lần đổi đường thứ {nth}.")),
            };
        };
        let store = self.store()?;
        let comparison = compare(&store, id, Pick::Change(change)).map_err(|error| format!("Không đọc được lịch sử: {error:#}"))?;
        let comparison = comparison.ok_or("Chưa đủ số đo để so sánh.")?;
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

    fn store(&self) -> Result<Store, String> {
        Store::open(&self.history).map_err(|error| format!("Không đọc được lịch sử: {error:#}"))
    }

    fn bot(&self, act: BotAct, service: Service, paint: Paint) -> Result<String, String> {
        let channel = Channel::Bot(service);
        if self.with(|monitor| monitor.state().outlet(channel).link.is_none())? {
            return Err(format!("Chưa nối {service}. Nối bằng: hopre-cli bot link {}", service.code()));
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
                Some(Delivery::Failed { reason, .. }) => Err(format!("Chưa gửi được: {}.", plain(&reason))),
                Some(_) => Ok(format!("Đã gửi tin thử. Mở {service} để xem.\n")),
                None => Err(format!("{service} chưa trả lời.")),
            };
        }
        self.with(|monitor| view::bots(&monitor.state(), now_ms(), paint))
    }

    fn report(&self, hosts: &[String], period: &Period, is_table: bool, out: &mut UnixStream) -> Result<String, String> {
        let now = now_ms();
        let range = period.range(now)?;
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
            return Err("Chưa theo dõi đích nào nên chưa có gì để báo cáo.".into());
        }
        let store = self.store()?;
        let period = report::file_name(&range);
        let broken = |error: anyhow::Error| format!("Không lập được báo cáo: {error:#}");
        let unsent = |error: io::Error| format!("Không gửi được báo cáo: {error}");
        if is_table {
            for source in &sources {
                let mut file = self.scratch().map_err(unsent)?;
                table::write(&store, source, &range, &mut file).map_err(broken)?;
                let size = file.metadata().map_err(unsent)?.len();
                file.rewind().map_err(unsent)?;
                hand_over(out, &format!("{} {period}", source.row.name()), "csv", size, &mut file).map_err(unsent)?;
            }
        } else {
            let page = page::write(&store, &sources, &range, now).map_err(broken)?;
            let name = match &sources[..] {
                [only] => only.row.name(),
                many => format!("Báo cáo {} đích", many.len()),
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
        [] => Err(format!("Không theo dõi đích nào tên “{}”. Xem các đích bằng: hopre-cli list", plain(name))),
        _ => {
            let addresses: Vec<_> = found.iter().map(|target| target.row.addr.to_string()).collect();
            Err(format!("“{host}” đang được đo qua nhiều địa chỉ. Hãy nêu rõ địa chỉ: {}", addresses.join(", ")))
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
