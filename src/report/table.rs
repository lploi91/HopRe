//! Số đo dạng CSV, mỗi dòng là một hop ở một lần đo. Sáu cột đầu giống tệp CSV của NetMon.

use super::Source;
use crate::history::{self, Measure};
use crate::model::{HopResult, Millis, ReplyKind, Round};
use crate::route::Route;
use crate::stats::{Bucket, Minute, Minutes, answers};
use crate::store::Store;
use crate::{format, report};
use anyhow::Result;
use std::fs::File;
use std::io::{self, BufWriter, Seek, Write};
use std::net::IpAddr;
use std::ops::Range;

/// Excel mở được nhiều nhất chừng này dòng, không kể dòng tên cột.
const EXCEL: usize = 1_048_575;
/// Excel chỉ hiểu đúng tiếng Việt khi tệp mở đầu bằng dấu BOM.
const HEAD: &str = "\u{feff}time,host,hop,address,rtt_ms,lost,sent,min_ms,max_ms\n";

/// Mỗi lần đo một dòng. Nhiều quá số dòng Excel mở được thì mỗi phút một dòng.
pub fn write(store: &Store, source: &Source, range: &Range<Millis>, file: &mut File) -> Result<()> {
    write_within(store, source, range, file, EXCEL)
}

fn write_within(store: &Store, source: &Source, range: &Range<Millis>, file: &mut File, most: usize) -> Result<()> {
    if !lines(store, source, range, Some(most), file)? {
        file.set_len(0)?;
        file.rewind()?;
        lines(store, source, range, None, file)?;
    }
    file.sync_all()?;
    Ok(())
}

/// `most` là `None` thì ghi theo phút, không giới hạn. Trả về `false` khi có nhiều hơn `most` dòng.
fn lines(store: &Store, source: &Source, range: &Range<Millis>, most: Option<usize>, file: &mut File) -> Result<bool> {
    let mut sheet = Sheet { source, out: BufWriter::new(file), count: 0, most: most.unwrap_or(usize::MAX), problem: None };
    sheet.out.write_all(HEAD.as_bytes())?;
    let mut minutes = Minutes::default();
    history::each(store, source.row.id, range, most.is_none(), |measure| match measure {
        Measure::Round(round) if most.is_some() => sheet.round(round),
        // Phần mới đo chưa có bản tóm tắt.
        Measure::Round(round) => _ = minutes.add(round).map(|minute| sheet.minute(&minute)),
        Measure::Minute(minute) => sheet.minute(minute),
    })?;
    _ = minutes.finish().map(|minute| sheet.minute(&minute));
    if let Some(problem) = sheet.problem {
        return Err(problem.into());
    }
    sheet.out.flush()?;
    Ok(sheet.count <= sheet.most)
}

struct Sheet<'a> {
    source: &'a Source,
    out: BufWriter<&'a mut File>,
    count: usize,
    most: usize,
    problem: Option<io::Error>,
}

impl Sheet<'_> {
    fn round(&mut self, round: &Round) {
        let source = self.source;
        let route = report::route_at(&source.routes, round.at).map(|row| &row.route);
        for (index, (hop, answer)) in round.hops.iter().zip(answers(round)).enumerate() {
            let from = match hop {
                // Đích có dòng riêng.
                HopResult::Reply { kind: ReplyKind::Destination, .. } => continue,
                HopResult::Reply { from, .. } if answer.is_some() => Some(*from),
                _ if index >= before_destination(route) => continue,
                _ => route.and_then(|route| route.addr(index)),
            };
            self.line(round.at, Some(index), from, &Bucket::of(answer));
        }
        self.line(round.at, None, Some(source.row.addr), &Bucket::of(round.destination_rtt()));
    }

    fn minute(&mut self, minute: &Minute) {
        let source = self.source;
        let route = report::route_at(&source.routes, minute.at).map(|row| &row.route);
        for (index, hop) in minute.hops.iter().enumerate().take(before_destination(route)) {
            self.line(minute.at, Some(index), route.and_then(|route| route.addr(index)), &hop.bucket);
        }
        self.line(minute.at, None, Some(source.row.addr), &minute.destination.bucket);
    }

    /// `hop` là `None` với đích.
    fn line(&mut self, at: Millis, hop: Option<usize>, addr: Option<IpAddr>, bucket: &Bucket) {
        self.count += 1;
        if self.count > self.most || self.problem.is_some() {
            return;
        }
        let time = format::local(at).format("%Y-%m-%d %H:%M:%S");
        let hop = hop.map_or("dich".into(), |index| (index + 1).to_string());
        let addr = addr.map_or(String::new(), |addr| addr.to_string());
        let ms = |us: Option<u32>| us.map_or(String::new(), |us| format!("{:.2}", f64::from(us) / 1000.0));
        let average = bucket.avg_us();
        let [average, least, most] = [average, average.map(|_| bucket.min_us), average.map(|_| bucket.max_us)].map(ms);
        let (host, lost, sent) = (&self.source.row.name(), bucket.lost, bucket.sent);
        self.problem = writeln!(self.out, "{time},{host},{hop},{addr},{average},{lost},{sent},{least},{most}").err();
    }
}

/// Số hop đứng trước đích. Các hop im lặng sau đó chỉ là chỗ chương trình đã đo thử, không thuộc đường đi.
fn before_destination(route: Option<&Route>) -> usize {
    route.map_or(0, |route| route.hops.len() - usize::from(route.reached))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::format::MINUTE;
    use crate::report::testing::{START, measured};
    use std::fs;

    fn csv(store: &Store, source: &Source, range: Range<Millis>, most: usize) -> Vec<String> {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("a.csv");
        write_within(store, source, &range, &mut File::create(&path).unwrap(), most).unwrap();
        let text = fs::read_to_string(path).unwrap();
        let time = |at: Millis| format::local(at).format("%Y-%m-%d ").to_string();
        text.lines().map(|line| line.replace(&time(START), "")).collect()
    }

    fn clock(at: Millis) -> String {
        format::local(at).format("%H:%M:%S").to_string()
    }

    #[test]
    fn every_measurement_is_a_line() {
        let (_dir, store, source) = measured();
        let lines = csv(&store, &source, START..START + 20_000, EXCEL);
        assert_eq!(lines[0], HEAD.trim_end());
        let (first, second) = (clock(START), clock(START + 10_000));
        let expected = [
            format!("{first},a.vn,1,10.0.0.1,10.00,0,1,10.00,10.00"),
            format!("{first},a.vn,2,10.0.0.2,10.00,0,1,10.00,10.00"),
            format!("{first},a.vn,dich,9.9.9.9,10.00,0,1,10.00,10.00"),
            format!("{second},a.vn,1,10.0.0.1,10.00,0,1,10.00,10.00"),
            format!("{second},a.vn,2,10.0.0.2,,1,1,,"),
            format!("{second},a.vn,dich,9.9.9.9,,1,1,,"),
        ];
        assert_eq!(lines[1..], expected, "hop im lặng sau đích không có dòng");
    }

    #[test]
    fn too_many_lines_become_one_per_minute() {
        let (_dir, mut store, source) = measured();
        let range = START..START + 2 * MINUTE;
        assert_eq!(csv(&store, &source, range.clone(), 36).len(), 37);
        let expected = [
            format!("{},a.vn,1,10.0.0.1,10.00,0,6,10.00,10.00", clock(START)),
            format!("{},a.vn,2,10.0.0.2,10.00,3,6,10.00,10.00", clock(START)),
            format!("{},a.vn,dich,9.9.9.9,10.00,3,6,10.00,10.00", clock(START)),
        ];
        let lines = csv(&store, &source, range.clone(), 35);
        assert_eq!((lines.len(), &lines[1..4]), (7, &expected[..]));
        // Lấy từ bản tóm tắt cũng phải ra đúng như vậy.
        store.summarize(START + MINUTE).unwrap();
        assert_eq!(csv(&store, &source, range, 35), lines);
    }

    #[test]
    fn old_measurements_come_from_the_summary() {
        let (_dir, mut store, source) = measured();
        store.summarize(START + MINUTE).unwrap();
        store.prune(START + MINUTE).unwrap();
        let lines = csv(&store, &source, START..START + 2 * MINUTE, EXCEL);
        assert_eq!(lines.len(), 1 + 3 + 6 * 3, "phút đầu ba dòng, phút sau đủ từng lần đo");
    }
}
