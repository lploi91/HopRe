//! Đọc những gì người dùng gõ sau `hopre-cli`.

use crate::format::{self, Edge};
use crate::lang::Lang;
use crate::model::{Millis, Port};
use crate::net::resolve::Family;
use crate::report::Unit;
use crate::send::Service;
use crate::{tr, trf};
use std::ops::{Range, RangeInclusive};
use std::path::PathBuf;

/// Nhịp đo cho phép, tính bằng mili giây.
const INTERVALS: RangeInclusive<u32> = 1000..=3_600_000;
const SLOW: RangeInclusive<u32> = 1..=10_000;
const LOSS: RangeInclusive<u32> = 1..=100;
/// `events` hiện chừng này sự việc gần nhất.
const EVENTS: usize = 20;

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Command {
    Help,
    Version,
    Run {
        data: Option<PathBuf>,
        socket: Option<PathBuf>,
    },
    Add {
        hosts: Vec<String>,
        family: Family,
    },
    Remove {
        hosts: Vec<String>,
        is_sure: bool,
    },
    Pause {
        hosts: Vec<String>,
        on: bool,
    },
    Interval {
        host: String,
        ms: u32,
    },
    List,
    Show {
        host: String,
    },
    /// Không nêu đích thì xem cả danh sách.
    Watch {
        host: Option<String>,
    },
    Changes {
        host: String,
        nth: usize,
    },
    Events {
        most: usize,
    },
    Alert {
        host: String,
        setting: Option<Setting>,
    },
    Bots,
    Bot {
        act: BotAct,
        service: Service,
    },
    Report {
        hosts: Vec<String>,
        period: Period,
        is_table: bool,
        folder: PathBuf,
        /// `None` là tiếng đang dùng.
        lang: Option<Lang>,
    },
    /// Không nêu tiếng nào thì xem đang dùng tiếng gì.
    Lang {
        lang: Option<Lang>,
    },
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Setting {
    Down(bool),
    Route(bool),
    /// Bật, tắt, hay đặt mức mới. Đặt mức mới thì cũng là bật.
    Slow(Level),
    Loss(Level),
    Port(Port, bool),
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Level {
    Switch(bool),
    At(u32),
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum BotAct {
    Link,
    Unlink,
    Test,
    Switch(bool),
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Period {
    /// Khoảng theo lịch, lùi lại `back` lần.
    Calendar { unit: Unit, back: u32 },
    /// Hai đầu tự gõ. Không nêu đầu cuối thì tới bây giờ.
    Between { from: String, to: Option<String> },
}

impl Period {
    pub fn range(&self, now: Millis) -> Result<Range<Millis>, String> {
        match self {
            Self::Calendar { unit, back } => Ok((0..*back).fold(unit.around(now), |range, _| unit.step(&range, false))),
            Self::Between { from, to } => {
                let read = |text: &str, edge| {
                    format::parse_moment(text, now, edge).ok_or(trf!(
                        "Không hiểu thời điểm “{text}”. Viết như “26/12/2026 08:00” hoặc “8h30”.",
                        "Cannot understand the time “{text}”. Write it like “26 Dec 2026 08:00” or “8:30”."
                    ))
                };
                let start = read(from, Edge::Start)?;
                let end = to.as_deref().map_or(Ok(now), |to| read(to, Edge::End))?;
                if start < end {
                    Ok(start..end)
                } else {
                    Err(tr!("Thời điểm bắt đầu phải trước thời điểm kết thúc.", "The start time must be before the end time.").into())
                }
            }
        }
    }
}

/// Các tham số còn lại sau tên lệnh, đã rút ra những lựa chọn bắt đầu bằng gạch ngang.
struct Rest {
    words: Vec<String>,
}

impl Rest {
    /// Có lựa chọn này không.
    fn flag(&mut self, names: &[&str]) -> bool {
        let count = self.words.len();
        self.words.retain(|word| !names.contains(&word.as_str()));
        self.words.len() < count
    }

    /// Giá trị của một lựa chọn, viết `--tên giá-trị` hoặc `--tên=giá-trị`.
    fn value(&mut self, name: &str) -> Result<Option<String>, String> {
        let prefix = format!("{name}=");
        if let Some(index) = self.words.iter().position(|word| word.starts_with(&prefix)) {
            return Ok(Some(self.words.remove(index)[prefix.len()..].to_owned()));
        }
        let Some(index) = self.words.iter().position(|word| word == name) else { return Ok(None) };
        self.words.remove(index);
        if index < self.words.len() && !self.words[index].starts_with('-') {
            Ok(Some(self.words.remove(index)))
        } else {
            Err(trf!("Thiếu giá trị sau {name}.", "Missing value after {name}."))
        }
    }

    /// Những từ không phải lựa chọn, có từ `least` tới `most` từ. `usage` là cách viết đúng.
    fn words(self, count: RangeInclusive<usize>, usage: &str) -> Result<Vec<String>, String> {
        if let Some(unknown) = self.words.iter().find(|word| word.starts_with('-')) {
            return Err(trf!(
                "Không có lựa chọn {unknown}. Cách dùng: hopre-cli {usage}",
                "There is no option {unknown}. Usage: hopre-cli {usage}"
            ));
        }
        if count.contains(&self.words.len()) {
            Ok(self.words)
        } else {
            Err(trf!("Cách dùng: hopre-cli {usage}", "Usage: hopre-cli {usage}"))
        }
    }
}

pub fn parse(args: &[String]) -> Result<Command, String> {
    let Some((name, rest)) = args.split_first() else { return Ok(Command::Help) };
    let mut rest = Rest { words: rest.to_vec() };
    if matches!(name.as_str(), "help" | "-h" | "--help") || rest.flag(&["-h", "--help"]) {
        return Ok(Command::Help);
    }
    let many = 1..=usize::MAX;
    match name.as_str() {
        "version" | "-V" | "--version" => Ok(Command::Version),
        "run" => {
            let (data, socket) = (rest.value("--data")?, rest.value("--socket")?);
            rest.words(0..=0, tr!("run [--data THƯ-MỤC] [--socket TỆP]", "run [--data FOLDER] [--socket FILE]"))?;
            Ok(Command::Run { data: data.map(Into::into), socket: socket.map(Into::into) })
        }
        "add" => {
            let family = match (rest.flag(&["-4"]), rest.flag(&["-6"])) {
                (false, false) => Family::Auto,
                (true, false) => Family::V4,
                (false, true) => Family::V6,
                (true, true) => Family::Both,
            };
            Ok(Command::Add { hosts: rest.words(many, tr!("add [-4] [-6] ĐÍCH...", "add [-4] [-6] TARGET..."))?, family })
        }
        "remove" | "rm" => {
            let is_sure = rest.flag(&["-y", "--yes"]);
            Ok(Command::Remove { hosts: rest.words(many, tr!("remove [--yes] ĐÍCH...", "remove [--yes] TARGET..."))?, is_sure })
        }
        "pause" => Ok(Command::Pause { hosts: rest.words(many, tr!("pause ĐÍCH...", "pause TARGET..."))?, on: true }),
        "resume" => Ok(Command::Pause { hosts: rest.words(many, tr!("resume ĐÍCH...", "resume TARGET..."))?, on: false }),
        "interval" => {
            let [host, seconds] = exactly(rest.words(2..=2, tr!("interval ĐÍCH SỐ-GIÂY", "interval TARGET SECONDS"))?);
            let ms = seconds.replace(',', ".").parse::<f64>().ok().map(|seconds| (seconds * 1000.0).round() as u32);
            let ms = ms
                .filter(|ms| INTERVALS.contains(ms))
                .ok_or(tr!("Nhịp đo phải từ 1 tới 3600 giây.", "The interval must be from 1 to 3600 seconds."))?;
            Ok(Command::Interval { host, ms })
        }
        "list" | "ls" => rest.words(0..=0, "list").map(|_| Command::List),
        "show" => rest.words(1..=1, tr!("show ĐÍCH", "show TARGET")).map(exactly).map(|[host]| Command::Show { host }),
        "watch" => rest.words(0..=1, tr!("watch [ĐÍCH]", "watch [TARGET]")).map(|words| Command::Watch { host: words.into_iter().next() }),
        "changes" => {
            let usage = tr!("changes ĐÍCH [LẦN-THỨ]", "changes TARGET [NUMBER]");
            let mut words = rest.words(1..=2, usage)?.into_iter();
            let (host, nth) = (words.next().unwrap_or_default(), words.next());
            let nth = nth
                .map_or(Some(1), |nth| nth.parse().ok())
                .filter(|nth| *nth > 0)
                .ok_or(trf!("Cách dùng: hopre-cli {usage}", "Usage: hopre-cli {usage}"))?;
            Ok(Command::Changes { host, nth })
        }
        "events" => {
            let words = rest.words(0..=1, tr!("events [SỐ-DÒNG]", "events [LINES]"))?;
            let most = words
                .first()
                .map_or(Some(EVENTS), |most| most.parse().ok())
                .ok_or(tr!("Cách dùng: hopre-cli events [SỐ-DÒNG]", "Usage: hopre-cli events [LINES]"))?;
            Ok(Command::Events { most })
        }
        "alert" => alert(rest),
        "bot" => bot(rest),
        "lang" => {
            let usage = "lang [vi|en]";
            let words = rest.words(0..=1, usage)?;
            let lang = words.first().map(|code| read_lang(code, usage)).transpose()?;
            Ok(Command::Lang { lang })
        }
        "report" => report(rest),
        _ => Err(trf!(
            "Không có lệnh “{name}”. Gõ hopre-cli help để xem các lệnh.",
            "There is no command “{name}”. Type hopre-cli help to see the commands."
        )),
    }
}

/// Số từ đã được kiểm tra trước khi gọi.
fn exactly<const N: usize>(words: Vec<String>) -> [String; N] {
    let mut words = words.into_iter();
    std::array::from_fn(|_| words.next().unwrap_or_default())
}

fn read_lang(code: &str, usage: &str) -> Result<Lang, String> {
    Lang::from_code(code).ok_or(trf!("Cách dùng: hopre-cli {usage}", "Usage: hopre-cli {usage}"))
}

fn switch(word: &str) -> Option<bool> {
    match word {
        "on" => Some(true),
        "off" => Some(false),
        _ => None,
    }
}

fn alert(rest: Rest) -> Result<Command, String> {
    let usage = tr!(
        "alert ĐÍCH [down|route on|off] [slow MS|on|off] [loss PHẦN-TRĂM|on|off] [tcp:CỔNG|udp:CỔNG on|off]",
        "alert TARGET [down|route on|off] [slow MS|on|off] [loss PERCENT|on|off] [tcp:PORT|udp:PORT on|off]"
    );
    let wrong = || trf!("Cách dùng: hopre-cli {usage}", "Usage: hopre-cli {usage}");
    let words = rest.words(1..=3, usage)?;
    let (name, value) = match &words[..] {
        [host] => return Ok(Command::Alert { host: host.clone(), setting: None }),
        [_, name] => (name.as_str(), None),
        [_, name, value, ..] => (name.as_str(), Some(value.as_str())),
        [] => return Err(wrong()),
    };
    let on = value.and_then(switch);
    let level = |range: RangeInclusive<u32>, unit: &str| match (on, value) {
        (Some(on), _) => Ok(Level::Switch(on)),
        (None, value) => {
            let number = value.and_then(|value| value.trim_end_matches(unit).parse().ok()).filter(|number| range.contains(number));
            number.map(Level::At).ok_or(trf!(
                "Mức của {name} phải từ {} tới {} {unit}, hoặc on, off.",
                "The limit for {name} must be from {} to {} {unit}, or on, off.",
                range.start(),
                range.end()
            ))
        }
    };
    let setting = match name {
        "down" => Setting::Down(on.ok_or_else(wrong)?),
        "route" => Setting::Route(on.ok_or_else(wrong)?),
        "slow" => Setting::Slow(level(SLOW, "ms")?),
        "loss" => Setting::Loss(level(LOSS, "%")?),
        code => {
            let port = Port::parse(&code.to_lowercase()).ok_or_else(wrong)?;
            // Chỉ nêu cổng thì là muốn canh nó.
            Setting::Port(port, if value.is_none() { true } else { on.ok_or_else(wrong)? })
        }
    };
    Ok(Command::Alert { host: words[0].clone(), setting: Some(setting) })
}

fn bot(rest: Rest) -> Result<Command, String> {
    const USAGE: &str = "bot [link|unlink|test|on|off zalo|telegram]";
    let words = rest.words(0..=2, USAGE)?;
    let [act, service] = match &words[..] {
        [] => return Ok(Command::Bots),
        [act, service] => [act, service],
        // Mã bot mà nằm ở đây thì cũng không chép lại vào lời báo.
        _ => return Err(trf!("Cách dùng: hopre-cli {USAGE}", "Usage: hopre-cli {USAGE}")),
    };
    let act = match act.as_str() {
        "link" => Some(BotAct::Link),
        "unlink" => Some(BotAct::Unlink),
        "test" => Some(BotAct::Test),
        other => switch(other).map(BotAct::Switch),
    };
    let service = Service::ALL.into_iter().find(|known| known.code() == service.to_lowercase());
    match (act, service) {
        (Some(act), Some(service)) => Ok(Command::Bot { act, service }),
        _ => Err(trf!("Cách dùng: hopre-cli {USAGE}", "Usage: hopre-cli {USAGE}")),
    }
}

fn report(mut rest: Rest) -> Result<Command, String> {
    let usage = tr!(
        "report [ĐÍCH...] [--hour|--day|--month [--ago SỐ]] [--from LÚC [--to LÚC]] [--csv] [--lang vi|en] [--out THƯ-MỤC]",
        "report [TARGET...] [--hour|--day|--month [--ago NUMBER]] [--from TIME [--to TIME]] [--csv] [--lang vi|en] [--out FOLDER]"
    );
    let is_table = rest.flag(&["--csv"]);
    let folder = rest.value("--out")?.map_or_else(|| PathBuf::from("."), PathBuf::from);
    let (from, to, back) = (rest.value("--from")?, rest.value("--to")?, rest.value("--ago")?);
    let units = [("--hour", Unit::Hour), ("--day", Unit::Day), ("--month", Unit::Month)];
    let chosen: Vec<Unit> = units.into_iter().filter(|(name, _)| rest.flag(&[name])).map(|(_, unit)| unit).collect();
    let lang = rest.value("--lang")?.map(|code| read_lang(&code, usage)).transpose()?;
    let hosts = rest.words(0..=usize::MAX, usage)?;
    let period = match (&chosen[..], from, to, back) {
        ([], Some(from), to, None) => Period::Between { from, to },
        ([] | [_], None, None, back) => {
            // Bản tóm tắt chỉ giữ 13 tháng, nên lùi xa hơn cũng không có gì.
            let back = back.map_or(Some(0), |back| back.parse().ok()).filter(|back| *back <= 10_000);
            Period::Calendar {
                unit: chosen.first().copied().unwrap_or(Unit::Day),
                back: back.ok_or(tr!("Số sau --ago phải từ 0 tới 10000.", "The number after --ago must be from 0 to 10000."))?,
            }
        }
        _ => {
            return Err(trf!(
                "Chỉ chọn một cách nêu khoảng thời gian. Cách dùng: hopre-cli {usage}",
                "Choose only one way to give the period. Usage: hopre-cli {usage}"
            ));
        }
    };
    Ok(Command::Report { hosts, period, is_table, folder, lang })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::lang::testing::in_english;

    fn read(line: &str) -> Result<Command, String> {
        parse(&line.split_whitespace().map(str::to_owned).collect::<Vec<_>>())
    }

    fn hosts(names: &[&str]) -> Vec<String> {
        names.iter().map(|name| (*name).to_owned()).collect()
    }

    #[test]
    fn targets_are_managed() {
        assert_eq!(read("add a.vn b.vn"), Ok(Command::Add { hosts: hosts(&["a.vn", "b.vn"]), family: Family::Auto }));
        assert_eq!(read("add -6 a.vn"), Ok(Command::Add { hosts: hosts(&["a.vn"]), family: Family::V6 }));
        assert_eq!(read("add a.vn -4 -6"), Ok(Command::Add { hosts: hosts(&["a.vn"]), family: Family::Both }));
        assert!(read("add").unwrap_err().contains("add [-4] [-6] ĐÍCH"));
        assert_eq!(read("remove a.vn"), Ok(Command::Remove { hosts: hosts(&["a.vn"]), is_sure: false }));
        assert_eq!(read("rm -y a.vn"), Ok(Command::Remove { hosts: hosts(&["a.vn"]), is_sure: true }));
        assert_eq!(read("interval a.vn 2,5"), Ok(Command::Interval { host: "a.vn".into(), ms: 2500 }));
        for wrong in ["0.5", "0", "-1", "3601", "nhanh", "NaN", "inf"] {
            assert!(read(&format!("interval a.vn {wrong}")).is_err(), "{wrong}");
        }
    }

    #[test]
    fn unknown_words_are_refused() {
        assert!(read("ad a.vn").unwrap_err().contains("“ad”"));
        assert!(read("list --all").unwrap_err().contains("--all"));
        assert!(read("list a.vn").is_err());
        assert_eq!(read(""), Ok(Command::Help));
        assert_eq!(read("report --help"), Ok(Command::Help));
    }

    #[test]
    fn alerts_are_set() {
        let setting = |line: &str| match read(&format!("alert a.vn {line}")) {
            Ok(Command::Alert { setting, .. }) => Ok(setting),
            other => Err(other),
        };
        assert_eq!(setting(""), Ok(None));
        assert_eq!(setting("down off"), Ok(Some(Setting::Down(false))));
        assert_eq!(setting("slow 150"), Ok(Some(Setting::Slow(Level::At(150)))));
        assert_eq!(setting("slow 150ms"), Ok(Some(Setting::Slow(Level::At(150)))));
        assert_eq!(setting("loss 5%"), Ok(Some(Setting::Loss(Level::At(5)))));
        assert_eq!(setting("loss off"), Ok(Some(Setting::Loss(Level::Switch(false)))));
        assert_eq!(setting("tcp:443"), Ok(Some(Setting::Port(Port::Tcp(443), true))));
        assert_eq!(setting("UDP:53 off"), Ok(Some(Setting::Port(Port::Udp(53), false))));
        for wrong in ["down", "slow", "slow 0", "loss 101", "tcp:0", "tcp:70000", "tcp:443 có", "443", "down on off"] {
            assert!(setting(wrong).is_err(), "{wrong}");
        }
    }

    #[test]
    fn bots_are_controlled() {
        assert_eq!(read("bot"), Ok(Command::Bots));
        assert_eq!(read("bot link Telegram"), Ok(Command::Bot { act: BotAct::Link, service: Service::Telegram }));
        assert_eq!(read("bot off zalo"), Ok(Command::Bot { act: BotAct::Switch(false), service: Service::Zalo }));
        assert!(read("bot link").is_err());
        let slip = read("bot link telegram 1234567:abcdefghijkl").unwrap_err();
        assert!(!slip.contains("abcdef"), "không nhắc lại mã bot: {slip}");
    }

    #[test]
    fn report_periods_are_read() {
        let period = |line: &str| match read(&format!("report {line}")) {
            Ok(Command::Report { period, .. }) => Ok(period),
            other => Err(other),
        };
        assert_eq!(period(""), Ok(Period::Calendar { unit: Unit::Day, back: 0 }));
        assert_eq!(period("a.vn --month --ago 1"), Ok(Period::Calendar { unit: Unit::Month, back: 1 }));
        assert_eq!(period("--from=26/12 --to=27/12"), Ok(Period::Between { from: "26/12".into(), to: Some("27/12".into()) }));
        for wrong in ["--day --month", "--day --from 8h", "--to 8h", "--ago x", "--from", "--ago 99999"] {
            assert!(period(wrong).is_err(), "{wrong}");
        }
        let all = read("report a.vn b.vn --csv --out /tmp/x").unwrap();
        let expected = Period::Calendar { unit: Unit::Day, back: 0 };
        assert_eq!(
            all,
            Command::Report { hosts: hosts(&["a.vn", "b.vn"]), period: expected, is_table: true, folder: "/tmp/x".into(), lang: None }
        );
    }

    #[test]
    fn periods_become_ranges() {
        let now = 1_798_600_000_000;
        let today = Unit::Day.around(now);
        let day = |back| Period::Calendar { unit: Unit::Day, back }.range(now).unwrap();
        assert_eq!(day(0), today);
        assert_eq!(day(1).end, today.start);
        assert_eq!(day(2).end, day(1).start);
        let between = |from: &str, to: Option<&str>| Period::Between { from: from.into(), to: to.map(Into::into) }.range(now);
        assert_eq!(between("0h", None), Ok(today.start..now));
        assert!(between("hôm qua", None).unwrap_err().contains("hôm qua"));
        assert!(between("10h", Some("9h")).is_err());
    }

    #[test]
    fn language_is_read() {
        assert_eq!(read("lang"), Ok(Command::Lang { lang: None }));
        assert_eq!(read("lang en"), Ok(Command::Lang { lang: Some(Lang::En) }));
        assert!(read("lang fr").is_err() && read("report --lang fr").is_err());
        assert!(matches!(read("report --lang en"), Ok(Command::Report { lang: Some(Lang::En), .. })));
    }

    #[test]
    fn mistakes_are_explained_in_english() {
        let slips = [
            "add",
            "remove",
            "pause",
            "resume",
            "interval a.vn",
            "interval a.vn 0",
            "show",
            "watch a b",
            "changes",
            "changes a.vn x",
            "events x",
            "alert",
            "alert a.vn down",
            "alert a.vn slow 0",
            "bot link",
            "report --ago x",
            "report --day --month",
            "report --from",
            "run x",
            "lang fr",
            "list --x",
            "la",
        ];
        for line in slips {
            in_english(&[], || read(line).expect_err(line));
        }
    }
}
