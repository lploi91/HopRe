//! Chạy `hopre-cli` thật trong tiến trình riêng: đổi tiếng ở một lệnh thì mọi lệnh sau, và cả dịch vụ, nói tiếng đó.
#![cfg(target_os = "linux")]

use std::path::Path;
use std::process::{Child, Command, Output, Stdio};
use std::time::{Duration, Instant};

struct Service(Child);

impl Drop for Service {
    fn drop(&mut self) {
        let _ = self.0.kill();
        let _ = self.0.wait();
    }
}

fn program(home: &Path) -> Command {
    let mut command = Command::new(env!("CARGO_BIN_EXE_hopre-cli"));
    command.env("XDG_DATA_HOME", home).env("HOME", home).env("HOPRE_SOCKET", home.join("hopre-cli/hopre.sock")).stdin(Stdio::null());
    command
}

fn ask(home: &Path, args: &[&str]) -> Output {
    program(home).args(args).output().unwrap()
}

/// Chữ in ra của một lệnh phải chạy được.
fn said(home: &Path, args: &[&str]) -> String {
    let output = ask(home, args);
    assert!(output.status.success(), "{args:?}: {}", String::from_utf8_lossy(&output.stderr));
    String::from_utf8(output.stdout).unwrap()
}

/// Lời báo lỗi của một lệnh phải hỏng.
fn refused(home: &Path, args: &[&str]) -> String {
    let output = ask(home, args);
    assert!(!output.status.success(), "{args:?} lẽ ra phải hỏng");
    String::from_utf8(output.stderr).unwrap()
}

fn start(home: &Path) -> Service {
    let service = Service(program(home).arg("run").stdout(Stdio::null()).stderr(Stdio::null()).spawn().unwrap());
    let deadline = Instant::now() + Duration::from_secs(20);
    while !ask(home, &["list"]).status.success() {
        assert!(Instant::now() < deadline, "dịch vụ không nhận lệnh");
        std::thread::sleep(Duration::from_millis(50));
    }
    service
}

fn is_vietnamese(text: &str) -> bool {
    text.chars().any(|c| c.is_alphabetic() && !c.is_ascii())
}

#[test]
fn language_is_switched_by_a_command_and_remembered() {
    let home = tempfile::tempdir().unwrap();
    let home = home.path();
    if !Path::new("/var/lib/hopre/lang").exists() {
        let unknown = refused(home, &["list"]);
        assert!(
            unknown.contains("HopRe chưa chạy") && unknown.contains("HopRe is not running"),
            "chưa biết tiếng nào thì nói cả hai: {unknown}"
        );
    }

    let service = start(home);
    assert!(is_vietnamese(&said(home, &["list"])), "mặc định là tiếng Việt");
    assert!(is_vietnamese(&said(home, &["lang"])));

    said(home, &["lang", "en"]);
    let english = |args: &[&str]| {
        let text = said(home, args);
        assert!(!text.trim().is_empty() && !is_vietnamese(&text), "{args:?}: {text}");
    };
    // Lệnh `lang` nói cách đổi bằng chính tiếng kia, để ai lỡ đổi nhầm cũng quay lại được.
    let current = said(home, &["lang"]);
    assert!(current.contains("English") && current.contains("hopre-cli lang vi"), "{current}");
    for args in [&["list"][..], &["help"], &["events"], &["bot"]] {
        english(args);
    }
    for args in [&["fly"][..], &["show", "nowhere.example"], &["lang", "fr"]] {
        let text = refused(home, args);
        assert!(!text.is_empty() && !is_vietnamese(&text), "{args:?}: {text}");
    }

    drop(service);
    let stopped = refused(home, &["list"]);
    assert!(stopped.contains("not running") && !is_vietnamese(&stopped), "dừng rồi vẫn nhớ tiếng: {stopped}");
    let _service = start(home);
    english(&["list"]);

    said(home, &["lang", "vi"]);
    assert!(is_vietnamese(&said(home, &["list"])) && is_vietnamese(&said(home, &["help"])));
}
