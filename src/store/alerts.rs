//! Nhật ký sự việc và những thứ cần canh, trong cơ sở dữ liệu.

use super::Store;
use crate::alert::watch::Watch;
use crate::alert::{EventRow, Limit, Log, News, Rules, Topic};
use crate::model::{Millis, Port};
use crate::send::Service;
use crate::send::queue::Post;
use anyhow::Result;
use rusqlite::{OptionalExtension, Params, params};
use std::collections::HashMap;

impl Store {
    /// Ghi các sự việc mới, hoặc ghi lại những sự việc đã có.
    pub fn save_events<'a>(&mut self, events: impl IntoIterator<Item = &'a EventRow>) -> Result<()> {
        let all = self.conn.transaction()?;
        all_events(&all, events)?;
        Ok(all.commit()?)
    }

    /// Mã của sự việc gần nhất.
    pub fn last_event(&self) -> Result<i64> {
        Ok(self.conn.query_row("SELECT coalesce(max(id), 0) FROM events", (), |row| row.get(0))?)
    }

    /// Lần trước chương trình dừng giữa lúc có sự việc: tính sự việc đó tới lần đo cuối cùng.
    pub fn cut_open_events(&self) -> Result<()> {
        let measured = "SELECT max(at) FROM rounds WHERE rounds.target = events.target";
        let sql = format!("UPDATE events SET cut = 1, last = max(first, coalesce(({measured}), 0)) WHERE last IS NULL");
        self.conn.execute(&sql, ())?;
        Ok(())
    }

    /// Các sự việc của một đích có dính tới khoảng từ `from` tới `to`, cũ trước.
    pub fn events(&self, target: i64, from: Millis, to: Millis) -> Result<Vec<EventRow>> {
        let chosen = "target = ?1 AND first <= ?3 AND (last IS NULL OR last >= ?2) ORDER BY first, id";
        self.select_events(chosen, (target, from, to))
    }

    /// Những sự việc gần đây nhất của mọi đích, cũ trước.
    pub fn recent_events(&self, most: usize) -> Result<Vec<EventRow>> {
        let mut events = self.select_events("true ORDER BY first DESC, id DESC LIMIT ?1", [most as i64])?;
        events.reverse();
        Ok(events)
    }

    fn select_events(&self, chosen: &str, values: impl Params) -> Result<Vec<EventRow>> {
        let sql = format!("SELECT id, target, topic, first, last, cut, detail FROM events WHERE {chosen}");
        let mut query = self.conn.prepare_cached(&sql)?;
        let mut rows = query.query(values)?;
        let mut events = Vec::new();
        while let Some(row) = rows.next()? {
            // Loại không nhận ra thì bỏ qua, không vì nó mà mất cả nhật ký.
            let Some(topic) = Topic::parse(row.get_ref(2)?.as_str()?) else { continue };
            let (id, target, first, last) = (row.get(0)?, row.get(1)?, row.get(3)?, row.get(4)?);
            events.push(EventRow { id, target, topic, first, last, cut: row.get(5)?, detail: row.get(6)? });
        }
        Ok(events)
    }

    pub fn prune_events(&self, before: Millis) -> Result<()> {
        self.conn.execute("DELETE FROM events WHERE last < ?1", [before])?;
        Ok(())
    }

    /// Những gì còn phải nhắn qua một dịch vụ, cũ trước.
    pub fn posts(&self, service: Service) -> Result<Vec<Post>> {
        let mut query = self.conn.prepare("SELECT event, known, fine FROM posts WHERE service = ?1")?;
        let rows = query.query_map([service.code()], |row| Ok((row.get(0)?, (row.get(1)?, row.get(2)?))))?;
        let told: HashMap<i64, (bool, Option<Millis>)> = rows.collect::<rusqlite::Result<_>>()?;
        let events = self.select_events("id IN (SELECT event FROM posts WHERE service = ?1) ORDER BY id", [service.code()])?;
        let post = |event: EventRow| told.get(&event.id).map(|&(is_known, fine)| Post { event, is_known, fine });
        Ok(events.into_iter().filter_map(post).collect())
    }

    /// Ghi lại những gì còn phải nhắn, thay cho lần ghi trước.
    pub fn save_posts(&mut self, service: Service, posts: &[Post]) -> Result<()> {
        let all = self.conn.transaction()?;
        all.execute("DELETE FROM posts WHERE service = ?1", [service.code()])?;
        for Post { event, is_known, fine } in posts {
            let sql = "INSERT INTO posts(service, event, known, fine) VALUES(?1, ?2, ?3, ?4)";
            all.prepare_cached(sql)?.execute((service.code(), event.id, is_known, fine))?;
        }
        Ok(all.commit()?)
    }

    /// Đích chưa được đặt quy tắc riêng thì theo mặc định.
    pub fn rules(&self, target: i64) -> Result<Rules> {
        let sql = "SELECT down, route, slow, slow_ms, loss, loss_percent FROM rules WHERE target = ?1";
        let read = |row: &rusqlite::Row| {
            let (slow, loss) = (Limit { on: row.get(2)?, value: row.get(3)? }, Limit { on: row.get(4)?, value: row.get(5)? });
            Ok(Rules { down: row.get(0)?, route: row.get(1)?, slow, loss })
        };
        Ok(self.conn.query_row(sql, [target], read).optional()?.unwrap_or_default())
    }

    pub fn set_rules(&self, target: i64, rules: &Rules) -> Result<()> {
        let Rules { down, route, slow, loss } = rules;
        let sql = "INSERT OR REPLACE INTO rules(target, down, route, slow, slow_ms, loss, loss_percent) VALUES(?1, ?2, ?3, ?4, ?5, ?6, ?7)";
        self.conn.execute(sql, (target, down, route, slow.on, slow.value, loss.on, loss.value))?;
        Ok(())
    }

    /// Các cổng cần canh của một đích, và cổng đó đã từng trả lời chưa.
    pub fn ports(&self, target: i64) -> Result<Vec<(Port, bool)>> {
        let mut query = self.conn.prepare_cached("SELECT port, answers FROM ports WHERE target = ?1")?;
        let rows = query.query_map([target], |row| Ok((Port::parse(row.get_ref(0)?.as_str()?), row.get(1)?)))?;
        let known = |(port, answers): (Option<Port>, bool)| port.map(|port| (port, answers));
        let mut ports: Vec<_> = rows.filter_map(|row| row.map(known).transpose()).collect::<rusqlite::Result<_>>()?;
        ports.sort_unstable();
        Ok(ports)
    }

    pub fn save_port(&self, target: i64, port: Port, answers: bool) -> Result<()> {
        self.conn.execute("INSERT OR REPLACE INTO ports(target, port, answers) VALUES(?1, ?2, ?3)", (target, port.code(), answers))?;
        Ok(())
    }

    pub fn remove_port(&self, target: i64, port: Port) -> Result<()> {
        self.conn.execute("DELETE FROM ports WHERE target = ?1 AND port = ?2", (target, port.code()))?;
        Ok(())
    }

    /// Bản 0.1 không ghi nhật ký. Dò lại các lần mất kết nối từ những số đo còn giữ, và lấy các lần đổi đường đã biết.
    pub(super) fn recall_events(&self) -> Result<()> {
        let mut log = Log::default();
        for target in self.targets()? {
            for row in self.routes(target.id)?.iter().filter(|row| !row.baseline) {
                log.note(target.id, News::Happened { topic: Topic::Route, at: row.first, detail: row.id.to_string() });
            }
            let mut watch = Watch::new(target.interval_ms.into(), false);
            let mut news = Vec::new();
            self.each_round(target.id, Millis::MIN, Millis::MAX, |round| news.extend(watch.round(round)))?;
            news.extend(watch.stop());
            for news in news {
                log.note(target.id, news);
            }
        }
        all_events(&self.conn, log.iter())
    }
}

fn all_events<'a>(conn: &rusqlite::Connection, events: impl IntoIterator<Item = &'a EventRow>) -> Result<()> {
    let sql = "INSERT OR REPLACE INTO events(id, target, topic, first, last, cut, detail) VALUES(?1, ?2, ?3, ?4, ?5, ?6, ?7)";
    let mut insert = conn.prepare_cached(sql)?;
    for EventRow { id, target, topic, first, last, cut, detail } in events {
        insert.execute(params![id, target, topic.code(), first, last, cut, detail])?;
    }
    Ok(())
}
