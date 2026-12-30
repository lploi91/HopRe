use super::*;
use crate::model::Round;
use crate::net::Control;
use crate::net::port::Outcome;
use crate::net::prober::Report;
use crate::route::testing::{DEST, round};
use crate::send::{Address, Contact, Failure, Token};
use std::net::IpAddr;

/// Mã bot trong tài liệu của Telegram, không phải mã thật.
const SECRET: &str = "123456:ABC-DEF1234ghIkl-zyx57W2v1u123ew11";

/// Mạng có một đích, đo được các vòng đã định sẵn rồi im.
#[derive(Default)]
struct Line {
    rounds: Mutex<Vec<Round>>,
}

impl Network for Line {
    fn probe(&self, target: IpAddr, control: &Control, report: &mut dyn FnMut(Report)) -> io::Result<()> {
        if target == DEST {
            let rounds = std::mem::take(&mut *self.rounds.lock().unwrap());
            rounds.into_iter().for_each(|round| report(Report { round, send_error: None }));
        }
        while !control.is_stopped() {
            thread::sleep(Duration::from_millis(2));
        }
        Ok(())
    }
    fn lookup(&self, host: &str) -> Result<Vec<IpAddr>, String> {
        match host {
            "hai.vn" => Ok(vec!["203.0.113.7".parse().unwrap(), "2001:db8::7".parse().unwrap()]),
            _ => Err(format!("Không tìm thấy “{host}”.")),
        }
    }
    fn name_of(&self, _: IpAddr) -> io::Result<Option<String>> {
        Ok(None)
    }
    fn check(&self, _: IpAddr, _: Port) -> Outcome {
        Outcome::Silent
    }
}

/// Bot có một người vừa nhắn, tên người đó có mã điều khiển terminal.
#[derive(Default)]
struct Post {
    delivered: Mutex<Vec<Vec<String>>>,
    is_broken: bool,
}

impl Carrier for Post {
    fn deliver(&self, _: &Address, lines: &[String]) -> Result<(), Failure> {
        if self.is_broken {
            return Err(Failure::Stuck("bot đã bị chặn".into()));
        }
        self.delivered.lock().unwrap().push(lines.to_vec());
        Ok(())
    }
    fn bot_name(&self, _: Service, _: &Token) -> Result<String, Failure> {
        Ok("canh_mang_bot".into())
    }
    fn listen(&self, _: Service, _: &Token, next: &mut i64) -> Result<Vec<Contact>, Failure> {
        thread::sleep(Duration::from_millis(5));
        *next += 1;
        Ok(vec![Contact { chat: "42".into(), name: "An\x1b[2J".into() }])
    }
}

struct Office {
    dir: tempfile::TempDir,
    desk: Arc<Desk>,
    post: Arc<Post>,
}

impl Office {
    fn open(rounds: Vec<Round>, post: Post) -> Self {
        let dir = tempfile::tempdir().unwrap();
        let post = Arc::new(post);
        let line = Arc::new(Line { rounds: Mutex::new(rounds) });
        let desk = Desk::start(&dir.path().join("history.db"), line, post.clone()).unwrap();
        desk.serve(&dir.path().join(SOCKET)).unwrap();
        Self { dir, desk, post }
    }
    fn call(&self) -> (UnixStream, BufReader<UnixStream>) {
        let stream = UnixStream::connect(self.dir.path().join(SOCKET)).unwrap();
        (stream.try_clone().unwrap(), BufReader::new(stream))
    }
    /// Gõ một lệnh, các từ cách nhau bằng dấu cách. `Err` là lệnh không làm được.
    fn say(&self, line: &str) -> Result<String, String> {
        let (mut out, mut replies) = self.call();
        let args: Vec<_> = line.split(' ').collect();
        tell(&mut out, &json!({ "args": args })).unwrap();
        let reply = read(&mut replies).unwrap().unwrap();
        let text = reply["text"].as_str().unwrap().to_owned();
        if reply["ok"] == true { Ok(text) } else { Err(text) }
    }
    fn link(&self) {
        let (mut out, mut replies) = self.call();
        tell(&mut out, &json!({ "pair": { "service": "telegram", "token": SECRET } })).unwrap();
        let deadline = Instant::now() + Duration::from_secs(10);
        loop {
            assert!(Instant::now() < deadline, "đợi mãi không nối được bot");
            let status = read(&mut replies).unwrap().unwrap();
            if status["step"] == "done" {
                return;
            }
            let heard = status["heard"].as_array().unwrap();
            assert!(heard.is_empty() || heard[..] == ["An[2J"], "{heard:?}");
            tell(&mut out, &json!({ "accept": (!heard.is_empty()).then_some(0) })).unwrap();
            thread::sleep(Duration::from_millis(5));
        }
    }
}

fn office() -> Office {
    Office::open(Vec::new(), Post::default())
}

/// Đổi đường ở hop 2 sau 20 vòng, vòng cuối cách đây vài giây.
fn moved() -> Vec<Round> {
    let start = now_ms() - 45_000;
    (0..40).map(|i| round(start + i * 1000, if i < 20 { "1 2 D" } else { "1 3 D" })).collect()
}

#[test]
fn targets_are_added_listed_and_removed() {
    let office = office();
    assert_eq!(office.say("add 9.9.9.9 8.8.8.8"), Ok("Đang theo dõi 9.9.9.9 (9.9.9.9).\nĐang theo dõi 8.8.8.8 (8.8.8.8).\n".into()));
    let problem = office.say("add 1.1.1.1 khong.co 9.9.9.9").unwrap_err();
    assert!(problem.starts_with("Đang theo dõi 1.1.1.1") && problem.contains("Không tìm thấy “khong.co”"), "{problem}");
    assert_eq!(problem.lines().count(), 3, "đích đã có thì phải nói ra: {problem}");
    assert_eq!(office.say("list").unwrap().lines().count(), 4);

    let problem = office.say("remove --yes 8.8.8.8 7.7.7.7").unwrap_err();
    assert!(problem.contains("“7.7.7.7”"), "{problem}");
    assert_eq!(office.say("list").unwrap().lines().count(), 4, "có tên sai thì không xoá gì");
    assert_eq!(office.say("remove --yes 8.8.8.8 8.8.8.8"), Ok("Đã xoá 8.8.8.8.\n".into()));
    assert_eq!(office.say("list").unwrap().lines().count(), 3);
}

#[test]
fn host_followed_over_both_families_must_be_named_by_address() {
    let office = office();
    office.say("add -4 -6 hai.vn").unwrap();
    let problem = office.say("pause hai.vn").unwrap_err();
    assert!(problem.contains("203.0.113.7") && problem.contains("2001:db8::7"), "{problem}");
    office.say("pause 2001:db8::7").unwrap();
    let list = office.say("list").unwrap();
    let paused: Vec<_> = list.lines().filter(|line| line.contains("tạm dừng")).collect();
    assert!(paused.len() == 1 && paused[0].contains("2001:db8::7"), "{list}");
}

#[test]
fn rules_and_ports_are_changed_one_at_a_time() {
    let office = office();
    office.say("add 9.9.9.9").unwrap();
    office.say("alert 9.9.9.9 slow 80").unwrap();
    office.say("alert 9.9.9.9 route off").unwrap();
    let rules = office.say("alert 9.9.9.9 tcp:443").unwrap();
    assert!(rules.contains("quá 80 ms") && rules.contains("tcp:443"), "{rules}");
    let off = |name: &str| rules.lines().any(|line| line.starts_with(name) && line.contains("tắt"));
    assert!(off("route") && off("loss") && !off("slow") && !off("down"), "{rules}");
    assert!(!office.say("alert 9.9.9.9 tcp:443 off").unwrap().contains("tcp:443"));
    assert!(office.say("alert 9.9.9.9 slow off").unwrap().contains("quá 80 ms"), "tắt đi vẫn nhớ mức cũ");
}

#[test]
fn changed_route_is_shown_beside_the_old_one() {
    let office = Office::open(moved(), Post::default());
    office.say("add 9.9.9.9").unwrap();
    let changed = |state: &State| (state.targets[0].recent.len() == 40).then_some(());
    office.desk.wait(Duration::from_secs(5), changed).unwrap().expect("đủ 40 vòng");
    let told = office.say("changes 9.9.9.9").unwrap();
    assert!(told.lines().any(|line| line.contains("10.0.0.2") && line.contains("đổi") && line.contains("10.0.0.3")), "{told}");
    assert_eq!(office.say("changes 9.9.9.9 2"), Err("Không có lần đổi đường thứ 2.\n".into()));
    assert!(office.say("events").unwrap().contains("9.9.9.9"));
}

#[test]
fn report_arrives_whole() {
    let office = Office::open(moved(), Post::default());
    assert!(office.say("report").unwrap_err().contains("Chưa theo dõi đích nào"));
    office.say("add 9.9.9.9").unwrap();
    let written = |state: &State| (state.targets[0].recent.len() == 40).then_some(());
    office.desk.wait(Duration::from_secs(5), written).unwrap().expect("đủ 40 vòng");
    for (args, ending, start, end) in
        [(vec!["report", "--hour"], "html", "<!", "</html>"), (vec!["report", "--csv"], "csv", "\u{feff}time", "")]
    {
        let (mut out, mut replies) = office.call();
        tell(&mut out, &json!({ "args": args })).unwrap();
        let file = read(&mut replies).unwrap().unwrap();
        assert_eq!(file["ending"], ending);
        let mut content = String::new();
        (&mut replies).take(file["size"].as_u64().unwrap()).read_to_string(&mut content).unwrap();
        assert!(content.starts_with(start) && content.trim_end().ends_with(end), "{ending}: {content:.200}");
        assert!(content.contains("9.9.9.9"));
        assert_eq!(read(&mut replies).unwrap().unwrap()["ok"], true);
    }
    let left: Vec<_> = fs::read_dir(office.dir.path()).unwrap().map(|file| file.unwrap().file_name()).collect();
    assert!(left.iter().all(|name| !name.to_string_lossy().starts_with("tam-")), "{left:?}");
}

#[test]
fn bot_is_linked_tried_and_unlinked() {
    let office = office();
    assert!(office.say("bot test telegram").unwrap_err().contains("hopre-cli bot link telegram"));
    office.link();
    let told = office.say("bot").unwrap();
    assert!(told.contains("canh_mang_bot") && !told.contains('\x1b') && !told.contains(SECRET), "{told}");
    let before = office.post.delivered.lock().unwrap().len();
    assert!(office.say("bot test telegram").unwrap().contains("Đã gửi tin thử"));
    assert_eq!(office.post.delivered.lock().unwrap().len(), before + 1);
    office.say("bot unlink telegram").unwrap();
    assert!(office.say("bot off telegram").is_err());
}

#[test]
fn leaving_halfway_stops_the_pairing() {
    let office = office();
    let (mut out, mut replies) = office.call();
    tell(&mut out, &json!({ "pair": { "service": "zalo", "token": SECRET } })).unwrap();
    read(&mut replies).unwrap().unwrap();
    assert!(office.desk.with(|monitor| monitor.state().pairing.is_some()).unwrap());
    drop((out, replies));
    let gone = |state: &State| state.pairing.is_none().then_some(());
    assert!(office.desk.wait(Duration::from_secs(5), gone).unwrap().is_some(), "bên kia bỏ đi mà vẫn còn đợi");
}

#[test]
fn nonsense_on_the_socket_does_no_harm() {
    let office = office();
    for junk in ["\n", "[]\n", "{\"args\":7}\n", "{\"pair\":{}}\n", "\u{1}\u{2}"] {
        let (mut out, mut replies) = office.call();
        out.write_all(junk.as_bytes()).unwrap();
        out.shutdown(std::net::Shutdown::Write).unwrap();
        let _ = replies.read_to_string(&mut String::new());
    }
    assert!(office.say("run").is_err());
    assert!(office.say("list").is_ok());
}

#[test]
fn stopping_keeps_what_was_measured_and_refuses_new_work() {
    let office = Office::open(moved(), Post::default());
    office.say("add 9.9.9.9").unwrap();
    let measured = |state: &State| (state.targets[0].recent.len() == 40).then_some(());
    office.desk.wait(Duration::from_secs(5), measured).unwrap().expect("đủ 40 vòng");
    office.desk.stop();
    assert_eq!(office.say("list"), Err("HopRe đang dừng.\n".into()));
    let again = Desk::start(&office.dir.path().join("history.db"), Arc::<Line>::default(), Arc::<Post>::default()).unwrap();
    assert_eq!(again.with(|monitor| monitor.state().targets[0].recent.len()), Ok(40));
}

#[test]
fn only_the_owner_and_the_group_may_give_orders() {
    let office = office();
    let mode = fs::metadata(office.dir.path().join(SOCKET)).unwrap().permissions().mode();
    assert_eq!(mode & 0o777, 0o660);
}
