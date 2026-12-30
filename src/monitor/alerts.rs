//! Những điều cần báo, và ghi lại những sự việc mà bộ quy tắc nhận ra.

use super::{Collector, lock};
use crate::alert::{News, Rules, Topic};

/// Bộ nhớ giữ chừng này sự việc gần nhất để hiện trong nhật ký.
pub(super) const MOST_EVENTS: usize = 500;

impl Collector {
    pub(super) fn set_rules(&mut self, id: i64, rules: Rules) {
        self.with_target(id, |target| target.rules = rules);
        let written = self.store.set_rules(id, &rules);
        self.note_disk(written);
        if let Some(probe) = self.probes.get_mut(&id) {
            let news = probe.watch.set_rules(&rules);
            self.note(id, news);
        }
        for topic in [Topic::Ping, Topic::Route, Topic::Slow, Topic::Loss].into_iter().filter(|topic| !rules.wants(*topic)) {
            self.desk.forget(id, Some(topic));
        }
    }

    pub(super) fn note(&mut self, target: i64, news: impl IntoIterator<Item = News>) {
        let mut state = lock(&self.state);
        let rules = state.target(target).map(|target| target.rules);
        let mut wanted = Vec::new();
        for news in news {
            if let Some(event) = state.events.note(target, news) {
                self.unsaved.insert(event.id, event.clone());
                wanted.extend(rules.filter(|rules| rules.wants(event.topic)).map(|_| event.clone()));
            }
        }
        state.events.trim(MOST_EVENTS);
        drop(state);
        self.desk.note(&wanted);
        if !self.unsaved.is_empty() {
            // Ghi ngay cùng các số đo, để tắt ngang thì nhật ký vẫn khớp với đồ thị.
            self.flush();
        }
    }
}
