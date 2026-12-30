//! Phía lệnh: gửi yêu cầu tới dịch vụ rồi in câu trả lời.

use super::args::{self, BotAct, Command};
use super::server::{self, SOCKET};
use super::table::clip;
use crate::home::cli_data_dir;
use crate::lang::{Lang, set_lang, with_lang};
use crate::report::file;
use crate::send::{Service, Token};
use crate::{AUTHOR_PAGE, NAME};
use crate::{tr, trf};
use nix::libc;
use nix::sys::termios::{LocalFlags, SetArg, SpecialCharacterIndices, tcgetattr, tcsetattr};
use serde_json::{Value, json};
use std::fs::File;
use std::io::{self, BufRead, BufReader, ErrorKind, IsTerminal, Read, Write};
use std::os::unix::net::UnixStream;
use std::path::{Path, PathBuf};
use std::sync::mpsc::{Receiver, TryRecvError, channel};
use std::thread;
use std::time::Duration;

/// Socket của dịch vụ do `install.sh` tạo.
const SERVICE_SOCKET: &str = "/run/hopre/hopre.sock";
/// Thư mục dữ liệu của dịch vụ đó.
const SERVICE_DATA: &str = "/var/lib/hopre";

fn help() -> &'static str {
    tr!(
        "\
Theo dõi traceroute tới nhiều đích suốt ngày đêm, không cần màn hình.

Cách dùng: hopre-cli LỆNH

Các đích
  add [-4] [-6] ĐÍCH...        Theo dõi thêm tên miền hoặc địa chỉ IP. Cả -4 lẫn -6 là đo cả hai
  list                         Các đích đang theo dõi
  pause ĐÍCH..., resume ĐÍCH... Tạm dừng, đo tiếp
  interval ĐÍCH SỐ-GIÂY        Đổi nhịp đo
  remove [--yes] ĐÍCH...       Thôi theo dõi và xoá lịch sử của đích

Xem
  show ĐÍCH                    Bảng hop của một đích
  watch [ĐÍCH]                 Như show và list, tự cập nhật mỗi giây. Ctrl+C để thoát
  changes ĐÍCH [LẦN-THỨ]       Đường cũ và đường mới đặt cạnh nhau; 1 là lần gần nhất
  events [SỐ-DÒNG]             Nhật ký: mất kết nối, đổi đường, vượt ngưỡng

Cảnh báo
  alert ĐÍCH                   Đang báo những gì
  alert ĐÍCH down|route on|off Báo khi mất kết nối, khi đổi đường
  alert ĐÍCH slow MS|off       Báo khi độ trễ trung bình một phút quá mức này
  alert ĐÍCH loss PHẦN-TRĂM|off Báo khi mất gói trong 5 phút quá mức này
  alert ĐÍCH tcp:443 [off]     Canh một cổng, tcp hoặc udp
  bot                          Đang gửi cảnh báo tới đâu
  bot link|test|on|off|unlink telegram|zalo

Báo cáo, lưu vào thư mục đang đứng
  report [ĐÍCH...] [--hour|--day|--month] [--ago SỐ] [--csv] [--out THƯ-MỤC]
                               Thêm --lang en để có báo cáo tiếng Anh
  report [ĐÍCH...] --from \"26/12 8h\" [--to \"26/12 17h30\"] [--csv]
                               Mặc định là hôm nay. --ago 1 là hôm qua, tháng trước...

Chạy
  run [--data THƯ-MỤC] [--socket TỆP]
                               Đo cho tới khi bị dừng. Dịch vụ cài bằng install.sh chạy lệnh này
  lang [vi|en]                 Đổi tiếng của các lệnh, tin nhắn và báo cáo
  version
",
        "\
Monitors traceroutes to many targets around the clock, no screen needed.

Usage: hopre-cli COMMAND

Targets
  add [-4] [-6] TARGET...      Monitor a domain name or IP address. Both -4 and -6 measures both
  list                         The monitored targets
  pause TARGET..., resume TARGET...
  interval TARGET SECONDS      Change how often to measure
  remove [--yes] TARGET...     Stop monitoring and delete the history of the target

View
  show TARGET                  Hop table of a target
  watch [TARGET]               Like show and list, updated every second. Ctrl+C to leave
  changes TARGET [NUMBER]      Old and new routes side by side; 1 is the latest change
  events [LINES]               Log: lost connections, route changes, limits passed

Alerts
  alert TARGET                 What is being alerted about
  alert TARGET down|route on|off Alert when the target is down, when the route changes
  alert TARGET slow MS|off     Alert when the one-minute average latency is over this
  alert TARGET loss PERCENT|off Alert when packet loss in 5 minutes is over this
  alert TARGET tcp:443 [off]   Watch a port, tcp or udp
  bot                          Where alerts are being sent
  bot link|test|on|off|unlink telegram|zalo

Reports, saved in the current folder
  report [TARGET...] [--hour|--day|--month] [--ago NUMBER] [--csv] [--out FOLDER]
                               Add --lang vi for a report in Vietnamese
  report [TARGET...] --from \"26 Dec 8:00\" [--to \"26 Dec 17:30\"] [--csv]
                               Today by default. --ago 1 is yesterday, last month...

Run
  run [--data FOLDER] [--socket FILE]
                               Measure until stopped. The service set up by install.sh runs this
  lang [vi|en]                 Change the language of commands, messages and reports
  version
"
    )
}

/// Làm theo những gì người dùng gõ. Trả về mã thoát: 0 là xong, 1 là không làm được, 2 là gõ sai.
pub fn main(args: &[String]) -> u8 {
    set_lang(chosen_lang().unwrap_or_default());
    let command = match args::parse(args) {
        Ok(command) => command,
        Err(reason) => {
            complain(&reason);
            return 2;
        }
    };
    let done = match command {
        Command::Help => say(help()),
        Command::Version => say(&format!("{NAME} {}\n{AUTHOR_PAGE}\n", env!("CARGO_PKG_VERSION"))),
        Command::Run { data, socket } => server::run(data, socket),
        Command::Watch { host } => watch(host),
        Command::Bot { act: BotAct::Link, service } => link(service),
        Command::Remove { hosts, is_sure: false } => confirm(&hosts).and_then(|()| relay(args, Path::new("."))),
        Command::Report { folder, .. } => relay(args, &folder),
        _ => relay(args, Path::new(".")),
    };
    match done {
        Ok(()) => 0,
        Err(reason) => {
            complain(&reason);
            1
        }
    }
}

/// In ra. Bên nhận đóng sớm, như `head`, thì không phải là lỗi.
fn say(text: &str) -> Result<(), String> {
    let mut out = io::stdout().lock();
    match out.write_all(text.as_bytes()).and_then(|()| out.flush()) {
        Err(error) if error.kind() != ErrorKind::BrokenPipe => Err(trf!("Không in ra được: {error}", "Cannot print: {error}")),
        _ => Ok(()),
    }
}

/// Nơi chứa socket của người đang gõ lệnh, nếu họ tự chạy chứ không qua dịch vụ.
fn own_socket() -> Option<PathBuf> {
    let chosen = std::env::var_os("HOPRE_SOCKET").filter(|path| !path.is_empty()).map(PathBuf::from);
    chosen.or_else(|| Some(cli_data_dir()?.join(SOCKET)))
}

/// Tiếng đã chọn bằng `hopre-cli lang`, đọc từ thư mục dữ liệu để biết được cả khi HopRe chưa chạy. `None` nếu chưa chọn, hoặc
/// người này không được đọc thư mục đó.
fn chosen_lang() -> Option<Lang> {
    let own = own_socket().unwrap_or_default();
    let mut folders = [own.parent().unwrap_or(&own), Path::new(SERVICE_DATA)];
    if !own.exists() && Path::new(SERVICE_SOCKET).exists() {
        folders.reverse();
    }
    folders.into_iter().find_map(Lang::saved)
}

fn complain(reason: &str) {
    let _ = writeln!(io::stderr(), "{}", reason.trim_end());
}

fn connect() -> Result<UnixStream, String> {
    let mut places: Vec<PathBuf> = own_socket().into_iter().collect();
    if std::env::var_os("HOPRE_SOCKET").is_none_or(|path| path.is_empty()) {
        places.push(SERVICE_SOCKET.into());
    }
    let mut problem = None;
    for place in places {
        match UnixStream::connect(&place) {
            Ok(stream) => return Ok(stream),
            Err(error) if matches!(error.kind(), ErrorKind::NotFound | ErrorKind::ConnectionRefused) => {}
            Err(error) => problem = Some((place, error)),
        }
    }
    // Trên các bản họ Red Hat, sudo không tìm trong /usr/local/bin, nên nói cả đường dẫn.
    let program = std::env::current_exe().map_or("hopre-cli".into(), |path| path.display().to_string());
    // Alpine dùng OpenRC và busybox, các bản khác gần như đều dùng systemd.
    let (start, join) = if Path::new("/sbin/openrc-run").exists() {
        ("rc-service hopre start", "addgroup $USER hopre")
    } else {
        ("systemctl start hopre", "usermod -aG hopre $USER")
    };
    let told = || match &problem {
        None => trf!(
            "HopRe chưa chạy. Đã cài dịch vụ thì bật bằng: sudo {start}\n\
             Chưa cài thì chạy ở một terminal khác: {program} run",
            "HopRe is not running. If the service is installed, start it with: sudo {start}\n\
             If not, run it in another terminal: {program} run"
        ),
        Some((_, error)) if error.kind() == ErrorKind::PermissionDenied => trf!(
            "Bạn chưa có quyền điều khiển HopRe. Thêm sudo vào trước lệnh: sudo {program} ...\n\
             Muốn khỏi cần sudo thì chạy lệnh này rồi đăng nhập lại: sudo {join}",
            "You do not have permission to control HopRe yet. Put sudo before the command: sudo {program} ...\n\
             To do without sudo, run this command and then log in again: sudo {join}"
        ),
        Some((place, error)) => trf!("Không nối được tới {}: {error}", "Cannot connect to {}: {error}", place.display()),
    };
    // Chưa biết người này đọc tiếng nào thì nói cả hai.
    Err(match chosen_lang() {
        Some(_) => told(),
        None => format!("{}\n\n{}", with_lang(Lang::Vi, told), with_lang(Lang::En, told)),
    })
}

fn lost(error: io::Error) -> String {
    trf!("Mất liên lạc với HopRe: {error}", "Lost contact with HopRe: {error}")
}

fn ask(out: &mut impl Write, request: &Value) -> Result<(), String> {
    out.write_all(format!("{request}\n").as_bytes()).map_err(lost)
}

fn hear(replies: &mut impl BufRead) -> Result<Value, String> {
    let mut line = String::new();
    if replies.read_line(&mut line).map_err(lost)? == 0 {
        return Err(tr!("HopRe vừa dừng giữa chừng.", "HopRe stopped half way.").into());
    }
    serde_json::from_str(&line).map_err(|error| lost(error.into()))
}

fn has_colour() -> bool {
    io::stdout().is_terminal() && std::env::var_os("NO_COLOR").is_none() && std::env::var_os("TERM").is_none_or(|term| term != "dumb")
}

/// Gửi lệnh, cất các tệp nhận được vào `folder`, và trả về lời đáp.
fn request(args: &[String], folder: &Path) -> Result<String, String> {
    let mut stream = connect()?;
    let width = io::stdout().is_terminal().then(|| screen().0);
    ask(&mut stream, &json!({ "args": args, "color": has_colour(), "width": width }))?;
    let mut replies = BufReader::new(stream);
    let mut saved = String::new();
    loop {
        let reply = hear(&mut replies)?;
        if let Some(size) = reply["size"].as_u64() {
            let text = |name: &str| reply[name].as_str().unwrap_or_default();
            let receive = |file: &mut File| {
                let received = io::copy(&mut (&mut replies).take(size), file)?;
                if received == size { file.sync_all() } else { Err(ErrorKind::UnexpectedEof.into()) }
            };
            let path = file::save(folder, text("file"), text("ending"), receive)?;
            saved += &trf!("Đã lưu {}\n", "Saved {}\n", path.display());
            continue;
        }
        let text = reply["text"].as_str().unwrap_or_default();
        return if reply["ok"].as_bool() == Some(true) { Ok(saved + text) } else { Err(saved + text) };
    }
}

fn relay(args: &[String], folder: &Path) -> Result<(), String> {
    say(&request(args, folder)?)
}

fn confirm(hosts: &[String]) -> Result<(), String> {
    if !io::stdin().is_terminal() {
        return Err(tr!(
            "Lệnh này xoá cả lịch sử đo. Chắc chắn thì thêm --yes.",
            "This command also deletes the history. If you are sure, add --yes."
        )
        .into());
    }
    say(&trf!(
        "Xoá {} cùng toàn bộ lịch sử đo? Gõ “co” để xoá: ",
        "Remove {} and all of its history? Type “yes” to remove: ",
        hosts.join(", ")
    ))?;
    let mut answer = String::new();
    io::stdin().read_line(&mut answer).map_err(|error| trf!("Không đọc được câu trả lời: {error}", "Cannot read the answer: {error}"))?;
    if matches!(answer.trim().to_lowercase().as_str(), "co" | "có" | "yes") {
        Ok(())
    } else {
        Err(tr!("Không xoá gì.", "Nothing was removed.").into())
    }
}

fn watch(host: Option<String>) -> Result<(), String> {
    let args = host.map_or(vec!["list".to_owned()], |host| vec!["show".to_owned(), host]);
    if !io::stdout().is_terminal() {
        return relay(&args, Path::new("."));
    }
    say("\x1b[2J")?;
    loop {
        let text = request(&args, Path::new("."))?;
        let (width, height) = screen();
        let lines: Vec<_> = text.lines().take(height.saturating_sub(1)).map(|line| clip(line, width) + "\x1b[K\n").collect();
        // Vẽ đè từ góc trên rồi xoá phần thừa, chứ xoá trắng trước thì màn hình nháy.
        say(&format!("\x1b[H{}\x1b[J", lines.concat()))?;
        thread::sleep(Duration::from_secs(1));
    }
}

/// Số cột và số dòng của terminal.
fn screen() -> (usize, usize) {
    let mut size = libc::winsize { ws_row: 0, ws_col: 0, ws_xpixel: 0, ws_ypixel: 0 };
    // SAFETY: `size` đúng kiểu mà yêu cầu này ghi vào.
    let known = unsafe { libc::ioctl(libc::STDOUT_FILENO, libc::TIOCGWINSZ, &raw mut size) } == 0;
    if known && size.ws_col > 0 && size.ws_row > 0 { (size.ws_col.into(), size.ws_row.into()) } else { (80, 24) }
}

fn link(service: Service) -> Result<(), String> {
    if !io::stdin().is_terminal() {
        return Err(tr!(
            "Lệnh này cần gõ trực tiếp trong terminal, vì phải chọn người nhận.",
            "This command must be typed in a terminal, because you have to choose the recipient."
        )
        .into());
    }
    // Kiểm tra trước, để không bắt người dùng đi lấy mã rồi mới báo là chưa chạy.
    drop(connect()?);
    say(&match service {
        Service::Zalo => tr!(
            "1. Trong Zalo, tìm “Zalo Bot Manager” rồi chọn “Tạo bot”. Tên bot phải bắt đầu bằng chữ “Bot”.\n\
             2. Zalo gửi mã của bot vào tin nhắn. Chép mã đó, dán vào đây rồi nhấn Enter. Mã không hiện ra khi dán.\n",
            "1. In Zalo, search for “Zalo Bot Manager” and choose “Tạo bot” (Create bot). The bot name must start with “Bot”.\n\
             2. Zalo sends you the bot token in a message. Copy the token, paste it here and press Enter. It is not shown when pasted.\n"
        )
        .to_owned(),
        Service::Telegram => tr!(
            "1. Trong Telegram, tìm “@BotFather”, nhắn “/newbot” rồi đặt tên theo lời hướng dẫn.\n\
             2. BotFather trả lời kèm mã của bot. Chép mã đó, dán vào đây rồi nhấn Enter. Mã không hiện ra khi dán.\n\
             Nhiều nhà mạng ở Việt Nam chặn Telegram. Máy này không vào được Telegram thì cũng không gửi được cảnh báo.\n",
            "1. In Telegram, search for “@BotFather”, send “/newbot” and choose a name as instructed.\n\
             2. BotFather replies with the bot token. Copy the token, paste it here and press Enter. It is not shown when pasted.\n\
             Many providers in Vietnam block Telegram. If this computer cannot reach Telegram, it cannot send alerts either.\n"
        )
        .to_owned(),
    })?;
    say(tr!("Mã của bot: ", "Bot token: "))?;
    let text = read_secret()?;
    say("\n")?;
    if Token::find(&text).is_none() {
        return Err(tr!(
            "Không thấy mã nào trong đoạn vừa dán. Mã gồm một dãy số, dấu hai chấm, rồi nhiều chữ và số.",
            "No token found in the pasted text. A token is a series of digits, a colon, then many letters and digits."
        )
        .into());
    }
    let mut stream = connect()?;
    ask(&mut stream, &json!({ "pair": { "service": service.code(), "token": text } }))?;
    let mut replies = BufReader::new(stream.try_clone().map_err(lost)?);
    let typed = typed_lines();
    let (mut shown, mut told, mut listening) = (0, None, false);
    loop {
        let status = hear(&mut replies)?;
        let text = |name: &str| status[name].as_str().unwrap_or_default().to_owned();
        let heard: Vec<_> = status["heard"].as_array().into_iter().flatten().filter_map(Value::as_str).collect();
        match status["step"].as_str() {
            Some("done") => {
                return say(&trf!(
                    "Đã nối. Mở {service} để xem lời chào mà {} vừa gửi.\n",
                    "Connected. Open {service} to see the greeting that {} has just sent.\n",
                    text("bot")
                ));
            }
            Some("token") => return Err(format!("{}.", text("problem"))),
            Some("gone") => {
                return Err(tr!("Việc nối bot đã bị dừng ở nơi khác.", "Connecting the bot was stopped from somewhere else.").into());
            }
            Some("listening") if !listening => {
                listening = true;
                let act = match service {
                    Service::Zalo => tr!("nhắn cho bot một câu bất kỳ", "send the bot any message"),
                    Service::Telegram => tr!(
                        "bấm “Start”. Muốn cả nhóm cùng nhận thì thêm bot vào nhóm",
                        "press “Start”. To alert a whole group, add the bot to the group"
                    ),
                };
                let bot = text("bot");
                say(&trf!(
                    "Đã tìm thấy {bot}.\n3. Mở {service} bằng tài khoản sẽ nhận cảnh báo, vào cuộc trò chuyện với {bot} rồi {act}.\n",
                    "Found {bot}.\n3. Open {service} with the account that will receive the alerts, go to the chat with {bot} and {act}.\n"
                ))?;
                say(tr!(
                    "4. Khi tên người nhận hiện ra bên dưới, gõ số đứng trước tên rồi nhấn Enter. Ctrl+C để thôi.\n",
                    "4. When the recipient's name appears below, type the number in front of it and press Enter. Ctrl+C to cancel.\n"
                ))?;
            }
            _ => {}
        }
        for (index, name) in heard.iter().enumerate().skip(shown) {
            say(&format!("  {}. {name}\n", index + 1))?;
        }
        shown = heard.len();
        let problem = [
            ("unsent", tr!("Chưa gửi được lời chào", "The greeting was not sent")),
            ("problem", tr!("Chưa nghe được tin nhắn", "Cannot receive messages")),
        ]
        .into_iter()
        .find_map(|(name, what)| status[name].as_str().map(|reason| format!("{what}: {reason}.\n")));
        if problem != told {
            say(problem.as_deref().unwrap_or_default())?;
            told = problem;
        }
        thread::sleep(Duration::from_millis(500));
        let chosen = match typed.try_recv() {
            Ok(line) => match line.trim().parse::<usize>().ok().filter(|number| (1..=shown).contains(number)) {
                Some(number) => Some(number - 1),
                None => {
                    say(tr!("Không có số đó trong danh sách.\n", "That number is not in the list.\n"))?;
                    None
                }
            },
            Err(TryRecvError::Empty) => None,
            Err(TryRecvError::Disconnected) => return Err(tr!("Chưa nối bot.", "The bot was not connected.").into()),
        };
        ask(&mut stream, &json!({ "accept": chosen }))?;
    }
}

/// Các dòng người dùng gõ, đọc ở luồng riêng để trong lúc đợi vẫn hiện được người vừa nhắn.
fn typed_lines() -> Receiver<String> {
    let (lines, typed) = channel();
    thread::spawn(move || {
        for line in io::stdin().lines().map_while(Result::ok) {
            if lines.send(line).is_err() {
                return;
            }
        }
    });
    typed
}

/// Đọc một dòng mà không hiện nó ra.
fn read_secret() -> Result<String, String> {
    /// Ctrl+C.
    const INTERRUPT: u8 = 3;
    let broken = |error: io::Error| trf!("Không đọc được từ bàn phím: {error}", "Cannot read from the keyboard: {error}");
    let usual = tcgetattr(io::stdin()).map_err(|error| broken(error.into()))?;
    let mut hidden = usual.clone();
    // Ctrl+C lúc này sẽ kết thúc dòng chứ không giết chương trình, để terminal kịp trở lại như cũ.
    hidden.local_flags &= !(LocalFlags::ECHO | LocalFlags::ISIG);
    hidden.control_chars[SpecialCharacterIndices::VEOL as usize] = INTERRUPT;
    tcsetattr(io::stdin(), SetArg::TCSANOW, &hidden).map_err(|error| broken(error.into()))?;
    let mut line = Vec::new();
    let read = io::stdin().lock().take(4096).read_until_any(&[b'\n', INTERRUPT], &mut line);
    let _ = tcsetattr(io::stdin(), SetArg::TCSANOW, &usual);
    read.map_err(broken)?;
    if line.contains(&INTERRUPT) {
        return Err(tr!("\nThôi, chưa nối bot.", "\nCancelled, the bot was not connected.").into());
    }
    Ok(String::from_utf8_lossy(&line).into_owned())
}

trait ReadUntilAny: Read {
    /// Đọc từng ký tự, để không nuốt mất những dòng gõ sau đó.
    fn read_until_any(&mut self, ends: &[u8], line: &mut Vec<u8>) -> io::Result<()> {
        let mut byte = [0];
        while self.read(&mut byte)? > 0 {
            line.push(byte[0]);
            if ends.contains(&byte[0]) {
                break;
            }
        }
        Ok(())
    }
}

impl<T: Read> ReadUntilAny for T {}
