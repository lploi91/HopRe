//! Lưu lịch sử vào SQLite.

use crate::model::{HopResult, Millis, ReplyKind, Round};
use crate::route::Route;
use crate::stats::{Bucket, Digest, HopStats, MINUTE, Minute, Minutes, Tally};
use crate::{tr, trf};
use anyhow::{Context, Result, bail};
use rusqlite::{Connection, OptionalExtension, Row, Transaction, TransactionBehavior};
use std::collections::HashMap;
use std::net::IpAddr;
use std::path::Path;
use std::sync::Arc;
use std::time::Duration;

mod alerts;
#[cfg(test)]
mod tests;

/// Số liệu "trước" và "sau" một lần đổi đường lấy trong khoảng này.
pub const END_WINDOW: Millis = 10 * 60 * 1000;

/// Tăng lên mỗi khi đổi cấu trúc bảng.
const VERSION: i64 = 3;

/// Mỗi vòng đo là một hàng, các hop nén trong một ô, để bảng không phình ra theo số hop.
/// `head` và `tail` của một đường chỉ được điền ngay trước khi số đo chi tiết bị xoá.
const SCHEMA: &str = "
    CREATE TABLE IF NOT EXISTS targets(
        id INTEGER PRIMARY KEY AUTOINCREMENT, host TEXT NOT NULL, addr TEXT NOT NULL UNIQUE,
        interval_ms INTEGER NOT NULL, paused INTEGER NOT NULL DEFAULT 0
    ) STRICT;
    CREATE TABLE IF NOT EXISTS rounds(
        target INTEGER NOT NULL, at INTEGER NOT NULL, hops BLOB NOT NULL, PRIMARY KEY(target, at)
    ) STRICT, WITHOUT ROWID;
    CREATE TABLE IF NOT EXISTS routes(
        id INTEGER PRIMARY KEY AUTOINCREMENT, target INTEGER NOT NULL, first INTEGER NOT NULL, last INTEGER NOT NULL,
        baseline INTEGER NOT NULL, reached INTEGER NOT NULL, hops TEXT NOT NULL, head TEXT, tail TEXT
    ) STRICT;
    CREATE INDEX IF NOT EXISTS routes_by_target ON routes(target, first);
    CREATE TABLE IF NOT EXISTS minutes(
        target INTEGER NOT NULL, at INTEGER NOT NULL, hops BLOB NOT NULL, PRIMARY KEY(target, at)
    ) STRICT, WITHOUT ROWID;
    CREATE TABLE IF NOT EXISTS events(
        id INTEGER PRIMARY KEY, target INTEGER NOT NULL, topic TEXT NOT NULL, first INTEGER NOT NULL, last INTEGER,
        cut INTEGER NOT NULL, detail TEXT NOT NULL
    ) STRICT;
    CREATE INDEX IF NOT EXISTS events_by_target ON events(target, first);
    CREATE INDEX IF NOT EXISTS events_by_time ON events(first);
    CREATE TABLE IF NOT EXISTS rules(
        target INTEGER PRIMARY KEY, down INTEGER NOT NULL, route INTEGER NOT NULL, slow INTEGER NOT NULL,
        slow_ms INTEGER NOT NULL, loss INTEGER NOT NULL, loss_percent INTEGER NOT NULL
    ) STRICT;
    CREATE TABLE IF NOT EXISTS ports(
        target INTEGER NOT NULL, port TEXT NOT NULL, answers INTEGER NOT NULL, PRIMARY KEY(target, port)
    ) STRICT, WITHOUT ROWID;
    CREATE TABLE IF NOT EXISTS posts(
        service TEXT NOT NULL, event INTEGER NOT NULL, known INTEGER NOT NULL, fine INTEGER, PRIMARY KEY(service, event)
    ) STRICT, WITHOUT ROWID;
    CREATE TABLE IF NOT EXISTS settings(name TEXT PRIMARY KEY, value TEXT NOT NULL) STRICT, WITHOUT ROWID;
";

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct TargetRow {
    pub id: i64,
    /// Tên người dùng đã nhập.
    pub host: String,
    pub addr: IpAddr,
    pub interval_ms: u32,
    pub paused: bool,
}

impl TargetRow {
    /// Tên để hiện ra. Một tên máy có thể được theo dõi qua cả IPv4 lẫn IPv6, nên phải nói rõ.
    pub fn name(&self) -> String {
        if self.addr.is_ipv6() && self.host.parse::<IpAddr>().is_err() { format!("{} (IPv6)", self.host) } else { self.host.clone() }
    }
}

/// Một đường đi và quãng thời gian nó được dùng.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct RouteRow {
    pub id: i64,
    pub first: Millis,
    /// Lần cuối còn thấy đường này.
    pub last: Millis,
    /// Đường khởi đầu của một địa chỉ, không tính là một lần đổi đường.
    pub baseline: bool,
    pub route: Route,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum End {
    /// Lúc đường vừa xuất hiện.
    Head,
    /// Ngay trước khi đường biến mất.
    Tail,
}

impl RouteRow {
    /// Khoảng thời gian lấy số liệu ở một đầu của đường.
    pub fn window(&self, end: End) -> (Millis, Millis) {
        match end {
            End::Head => (self.first, self.last.min(self.first + END_WINDOW)),
            End::Tail => (self.first.max(self.last - END_WINDOW), self.last),
        }
    }
}

pub struct Store {
    conn: Connection,
}

impl Store {
    pub fn open(path: &Path) -> Result<Self> {
        if let Some(folder) = path.parent() {
            std::fs::create_dir_all(folder)
                .with_context(|| trf!("Không tạo được thư mục {}", "Cannot create the folder {}", folder.display()))?;
        }
        let conn = Connection::open(path).with_context(|| trf!("Không mở được {}", "Cannot open {}", path.display()))?;
        conn.busy_timeout(Duration::from_secs(5))?;
        // WAL cho phép giao diện đọc trong lúc luồng đo đang ghi.
        conn.pragma_update(None, "journal_mode", "WAL")?;
        conn.pragma_update(None, "synchronous", "NORMAL")?;
        let version: i64 = conn.query_row("PRAGMA user_version", (), |row| row.get(0))?;
        if version > VERSION {
            bail!(trf!(
                "{} do một phiên bản mới hơn tạo ra, bản này không đọc được",
                "{} was made by a newer version and cannot be read by this one",
                path.display()
            ));
        }
        conn.execute_batch(SCHEMA)?;
        let store = Self { conn };
        if version < VERSION {
            store.upgrade()?;
        }
        Ok(store)
    }

    fn upgrade(&self) -> Result<()> {
        let all = Transaction::new_unchecked(&self.conn, TransactionBehavior::Immediate)?;
        // Đọc lại khi đã giữ quyền ghi, vì kết nối khác có thể vừa làm xong.
        let version: i64 = all.query_row("PRAGMA user_version", (), |row| row.get(0))?;
        if version == 1 {
            self.recall_events()?;
        }
        all.pragma_update(None, "user_version", VERSION)?;
        Ok(all.commit()?)
    }

    /// Những lựa chọn của người dùng cần nhớ cho lần mở sau.
    pub fn settings(&self) -> Result<HashMap<String, String>> {
        let mut query = self.conn.prepare("SELECT name, value FROM settings")?;
        let rows = query.query_map((), |row| Ok((row.get(0)?, row.get(1)?)))?;
        Ok(rows.collect::<rusqlite::Result<_>>()?)
    }

    pub fn remember(&self, name: &str, value: &str) -> Result<()> {
        self.conn.execute("INSERT OR REPLACE INTO settings(name, value) VALUES(?1, ?2)", (name, value))?;
        Ok(())
    }

    pub fn targets(&self) -> Result<Vec<TargetRow>> {
        let mut query = self.conn.prepare("SELECT id, host, addr, interval_ms, paused FROM targets ORDER BY id")?;
        let rows = query.query_map((), |row| {
            let addr: String = row.get(2)?;
            Ok((row.get(0)?, row.get(1)?, addr, row.get(3)?, row.get(4)?))
        })?;
        let mut targets = Vec::new();
        for row in rows {
            let (id, host, addr, interval_ms, paused) = row?;
            let addr = addr.parse().with_context(|| trf!("Địa chỉ hỏng trong dữ liệu: {addr}", "Broken address in the data: {addr}"))?;
            targets.push(TargetRow { id, host, addr, interval_ms, paused });
        }
        Ok(targets)
    }

    /// Báo lỗi nếu địa chỉ này đã có trong danh sách.
    pub fn add_target(&self, host: &str, addr: IpAddr, interval_ms: u32) -> Result<i64> {
        let known: Option<String> =
            self.conn.query_row("SELECT host FROM targets WHERE addr = ?1", [addr.to_string()], |row| row.get(0)).optional()?;
        if let Some(known) = known {
            bail!(trf!(
                "Địa chỉ {addr} đã có trong danh sách với tên “{known}”.",
                "The address {addr} is already in the list as “{known}”."
            ));
        }
        let sql = "INSERT INTO targets(host, addr, interval_ms) VALUES(?1, ?2, ?3)";
        self.conn.execute(sql, (host, addr.to_string(), interval_ms))?;
        Ok(self.conn.last_insert_rowid())
    }

    pub fn update_target(&self, row: &TargetRow) -> Result<()> {
        let sql = "UPDATE targets SET host = ?2, addr = ?3, interval_ms = ?4, paused = ?5 WHERE id = ?1";
        self.conn.execute(sql, (row.id, &row.host, row.addr.to_string(), row.interval_ms, row.paused))?;
        Ok(())
    }

    pub fn remove_target(&mut self, id: i64) -> Result<()> {
        let all = self.conn.transaction()?;
        all.execute("DELETE FROM rounds WHERE target = ?1", [id])?;
        all.execute("DELETE FROM minutes WHERE target = ?1", [id])?;
        all.execute("DELETE FROM routes WHERE target = ?1", [id])?;
        all.execute("DELETE FROM posts WHERE event IN (SELECT id FROM events WHERE target = ?1)", [id])?;
        all.execute("DELETE FROM events WHERE target = ?1", [id])?;
        all.execute("DELETE FROM ports WHERE target = ?1", [id])?;
        all.execute("DELETE FROM rules WHERE target = ?1", [id])?;
        all.execute("DELETE FROM targets WHERE id = ?1", [id])?;
        Ok(all.commit()?)
    }

    pub fn add_rounds(&mut self, batch: &[(i64, Arc<Round>)]) -> Result<()> {
        let all = self.conn.transaction()?;
        {
            let mut insert = all.prepare_cached("INSERT OR REPLACE INTO rounds(target, at, hops) VALUES(?1, ?2, ?3)")?;
            for (target, round) in batch {
                insert.execute((target, round.at, encode_hops(&round.hops)))?;
            }
        }
        Ok(all.commit()?)
    }

    /// Các vòng đo từ `from` tới `to`, tính cả hai đầu.
    pub fn each_round(&self, target: i64, from: Millis, to: Millis, mut visit: impl FnMut(&Round)) -> Result<()> {
        let sql = "SELECT at, hops FROM rounds WHERE target = ?1 AND at BETWEEN ?2 AND ?3 ORDER BY at";
        let mut query = self.conn.prepare_cached(sql)?;
        let mut rows = query.query((target, from, to))?;
        let mut round = Round { at: 0, hops: Vec::new() };
        while let Some(row) = rows.next()? {
            round.at = row.get(0)?;
            decode_hops(row.get_ref(1)?.as_blob()?, &mut round.hops)
                .context(tr!("Số đo trong dữ liệu bị hỏng", "A measurement in the data is broken"))?;
            visit(&round);
        }
        Ok(())
    }

    /// Tóm tắt các phút đã qua hẳn trước `until`. Phút nào tóm tắt rồi thì không đụng tới nữa.
    pub fn summarize(&mut self, until: Millis) -> Result<()> {
        let until = until.div_euclid(MINUTE) * MINUTE;
        for target in self.targets()? {
            let from = self.summarized_until(target.id, until)?.unwrap_or(Millis::MIN);
            let (mut minutes, mut finished) = (Minutes::default(), Vec::new());
            self.each_round(target.id, from, until - 1, |round| finished.extend(minutes.add(round)))?;
            finished.extend(minutes.finish());
            let all = self.conn.transaction()?;
            {
                let mut insert = all.prepare_cached("INSERT INTO minutes(target, at, hops) VALUES(?1, ?2, ?3)")?;
                for minute in &finished {
                    insert.execute((target.id, minute.at, encode_minute(minute)))?;
                }
            }
            all.commit()?;
        }
        Ok(())
    }

    /// Các phút đã tóm tắt từ `from` tới `to`, tính cả hai đầu.
    pub fn each_minute(&self, target: i64, from: Millis, to: Millis, mut visit: impl FnMut(&Minute)) -> Result<()> {
        let sql = "SELECT at, hops FROM minutes WHERE target = ?1 AND at BETWEEN ?2 AND ?3 ORDER BY at";
        let mut query = self.conn.prepare_cached(sql)?;
        let mut rows = query.query((target, from, to))?;
        while let Some(row) = rows.next()? {
            let minute = decode_minute(row.get(0)?, row.get_ref(1)?.as_blob()?)
                .context(tr!("Bản tóm tắt trong dữ liệu bị hỏng", "A summary in the data is broken"))?;
            visit(&minute);
        }
        Ok(())
    }

    /// Số đo trước lúc này đều đã có bản tóm tắt. Các phút từ `now` trở đi không được tính, vì chúng được ghi khi đồng hồ
    /// của máy còn chạy sai về phía trước.
    pub fn summarized_until(&self, target: i64, now: Millis) -> Result<Option<Millis>> {
        let sql = "SELECT max(at) FROM minutes WHERE target = ?1 AND at < ?2";
        let last: Option<Millis> = self.conn.prepare_cached(sql)?.query_row((target, now), |row| row.get(0))?;
        Ok(last.map(|at| at + MINUTE))
    }

    /// Vòng đo cũ nhất còn đủ chi tiết.
    pub fn oldest_round(&self, target: i64) -> Result<Option<Millis>> {
        let sql = "SELECT min(at) FROM rounds WHERE target = ?1";
        Ok(self.conn.prepare_cached(sql)?.query_row([target], |row| row.get(0))?)
    }

    pub fn prune_minutes(&mut self, before: Millis) -> Result<()> {
        self.conn.execute("DELETE FROM minutes WHERE at < ?1", [before])?;
        Ok(())
    }

    pub fn add_route(&self, target: i64, first: Millis, last: Millis, baseline: bool, route: &Route) -> Result<i64> {
        let sql = "INSERT INTO routes(target, first, last, baseline, reached, hops) VALUES(?1, ?2, ?3, ?4, ?5, ?6)";
        self.conn.execute(sql, (target, first, last, baseline, route.reached, route.encode()))?;
        Ok(self.conn.last_insert_rowid())
    }

    pub fn update_route(&self, id: i64, last: Millis, route: &Route) -> Result<()> {
        // Đường được dùng tiếp thì phần tóm tắt "10 phút cuối" đã lưu không còn đúng.
        let sql = "UPDATE routes SET last = ?2, reached = ?3, hops = ?4, tail = CASE last WHEN ?2 THEN tail END WHERE id = ?1";
        self.conn.prepare_cached(sql)?.execute((id, last, route.reached, route.encode()))?;
        Ok(())
    }

    /// Các đường đã đi, cũ trước.
    pub fn routes(&self, target: i64) -> Result<Vec<RouteRow>> {
        let sql = "SELECT id, first, last, baseline, reached, hops FROM routes WHERE target = ?1 ORDER BY first, id";
        let mut query = self.conn.prepare_cached(sql)?;
        let rows = query.query_map([target], read_route)?;
        rows.map(|row| row?.context(tr!("Đường đi trong dữ liệu bị hỏng", "A route in the data is broken"))).collect()
    }

    pub fn window_stats(&self, target: i64, from: Millis, to: Millis) -> Result<Vec<HopStats>> {
        let mut tally = Tally::default();
        self.each_round(target, from, to, |round| tally.add(round))?;
        Ok(tally.finish())
    }

    /// Số liệu ở một đầu của đường đi. Vẫn trả lời được sau khi số đo chi tiết đã bị xoá.
    pub fn end_stats(&self, target: i64, row: &RouteRow, end: End) -> Result<Vec<HopStats>> {
        let sql = format!("SELECT {} FROM routes WHERE id = ?1", column(end));
        let saved: Option<String> = self.conn.query_row(&sql, [row.id], |r| r.get(0)).optional()?.flatten();
        if let Some(text) = saved {
            return decode_stats(&text).context(tr!("Số liệu tóm tắt trong dữ liệu bị hỏng", "A statistics summary in the data is broken"));
        }
        let (from, to) = row.window(end);
        self.window_stats(target, from, to)
    }

    /// Xoá số đo trước `before`, giữ lại các lần đổi đường cùng số liệu tóm tắt của chúng.
    pub fn prune(&mut self, before: Millis) -> Result<()> {
        for target in self.targets()? {
            for row in self.routes(target.id)? {
                for end in [End::Head, End::Tail] {
                    if row.window(end).0 < before {
                        let summary = encode_stats(&self.end_stats(target.id, &row, end)?);
                        let sql = format!("UPDATE routes SET {0} = ?2 WHERE id = ?1 AND {0} IS NULL", column(end));
                        self.conn.execute(&sql, (row.id, summary))?;
                    }
                }
            }
            self.conn.execute("DELETE FROM rounds WHERE target = ?1 AND at < ?2", (target.id, before))?;
        }
        Ok(())
    }
}

fn column(end: End) -> &'static str {
    match end {
        End::Head => "head",
        End::Tail => "tail",
    }
}

fn read_route(row: &Row) -> rusqlite::Result<Option<RouteRow>> {
    let hops: String = row.get(5)?;
    let Some(route) = Route::decode(&hops, row.get(4)?) else { return Ok(None) };
    Ok(Some(RouteRow { id: row.get(0)?, first: row.get(1)?, last: row.get(2)?, baseline: row.get(3)?, route }))
}

/// Cộng vào loại của trả lời từ địa chỉ IPv6.
const IS_V6: u8 = 3;

/// Mỗi hop một byte loại; nếu có trả lời thì thêm địa chỉ (4 byte, IPv6 là 16) và 4 byte độ trễ.
fn encode_hops(hops: &[HopResult]) -> Vec<u8> {
    let mut bytes = Vec::with_capacity(hops.len() * 9);
    for hop in hops {
        let HopResult::Reply { from, rtt_us, kind } = hop else {
            bytes.push(0);
            continue;
        };
        let kind = match kind {
            ReplyKind::Transit => 1,
            ReplyKind::Destination => 2,
            ReplyKind::Unreachable => 3,
        };
        match from {
            IpAddr::V4(from) => {
                bytes.push(kind);
                bytes.extend(from.octets());
            }
            IpAddr::V6(from) => {
                bytes.push(kind + IS_V6);
                bytes.extend(from.octets());
            }
        }
        bytes.extend(rtt_us.to_le_bytes());
    }
    bytes
}

fn decode_hops(mut bytes: &[u8], hops: &mut Vec<HopResult>) -> Option<()> {
    hops.clear();
    while let Some((&code, rest)) = bytes.split_first() {
        let is_v6 = code > IS_V6;
        let kind = match if is_v6 { code - IS_V6 } else { code } {
            0 => {
                hops.push(HopResult::Lost);
                bytes = rest;
                continue;
            }
            1 => ReplyKind::Transit,
            2 => ReplyKind::Destination,
            3 => ReplyKind::Unreachable,
            _ => return None,
        };
        let (from, rest): (IpAddr, _) = if is_v6 {
            let (from, rest) = rest.split_first_chunk::<16>()?;
            ((*from).into(), rest)
        } else {
            let (from, rest) = rest.split_first_chunk::<4>()?;
            ((*from).into(), rest)
        };
        let (rtt, rest) = rest.split_first_chunk::<4>()?;
        hops.push(HopResult::Reply { from, rtt_us: u32::from_le_bytes(*rtt), kind });
        bytes = rest;
    }
    Some(())
}

/// Đích trước, rồi tới từng hop. Các số nhỏ chỉ chiếm một hai byte, nên mỗi phút tốn khoảng 10 byte một hop.
fn encode_minute(minute: &Minute) -> Vec<u8> {
    let mut bytes = Vec::with_capacity(12 * (minute.hops.len() + 1));
    let mut put = |mut number: u32| {
        while number > 0x7f {
            bytes.push(number as u8 | 0x80);
            number >>= 7;
        }
        bytes.push(number as u8);
    };
    for Digest { bucket, jitter_us } in [&minute.destination].into_iter().chain(&minute.hops) {
        put(bucket.sent);
        put(bucket.lost);
        if let Some(average) = bucket.avg_us() {
            put(bucket.min_us);
            put(average - bucket.min_us);
            put(bucket.max_us - average);
            put(jitter_us.map_or(0, |jitter| jitter + 1));
        }
    }
    bytes
}

fn decode_minute(at: Millis, mut bytes: &[u8]) -> Option<Minute> {
    let mut digests = Vec::new();
    while !bytes.is_empty() {
        let mut next = || {
            let mut number = 0;
            for shift in (0..32).step_by(7) {
                let (byte, rest) = bytes.split_first()?;
                bytes = rest;
                number |= u32::from(byte & 0x7f) << shift;
                if byte & 0x80 == 0 {
                    return Some(number);
                }
            }
            None
        };
        let (sent, lost) = (next()?, next()?);
        let mut digest = Digest { bucket: Bucket { sent, lost, ..Bucket::default() }, jitter_us: None };
        let answered = sent.checked_sub(lost)?;
        if answered > 0 {
            let (min_us, above, below) = (next()?, next()?, next()?);
            let average = min_us.checked_add(above)?;
            digest.bucket =
                Bucket { min_us, max_us: average.checked_add(below)?, sum_us: u64::from(average) * u64::from(answered), ..digest.bucket };
            digest.jitter_us = next()?.checked_sub(1);
        }
        digests.push(digest);
    }
    let mut digests = digests.into_iter();
    Some(Minute { at, destination: digests.next()?, hops: digests.collect() })
}

/// Mỗi hop là 7 số cách nhau bằng dấu phẩy, `-` là không có; các hop cách nhau bằng dấu chấm phẩy.
fn encode_stats(stats: &[HopStats]) -> String {
    let number = |n: Option<u32>| n.map_or("-".to_owned(), |n| n.to_string());
    let hop = |s: &HopStats| [Some(s.sent), Some(s.lost), s.last_us, s.avg_us, s.min_us, s.max_us, s.jitter_us].map(number).join(",");
    stats.iter().map(hop).collect::<Vec<_>>().join(";")
}

fn decode_stats(text: &str) -> Option<Vec<HopStats>> {
    let hop = |text: &str| {
        let number = |n: &str| if n == "-" { Some(None) } else { n.parse().ok().map(Some) };
        let numbers = text.split(',').map(number).collect::<Option<Vec<Option<u32>>>>()?;
        let [sent, lost, last_us, avg_us, min_us, max_us, jitter_us] = numbers.try_into().ok()?;
        Some(HopStats { sent: sent?, lost: lost?, last_us, avg_us, min_us, max_us, jitter_us })
    };
    text.split(';').filter(|hop| !hop.is_empty()).map(hop).collect()
}
