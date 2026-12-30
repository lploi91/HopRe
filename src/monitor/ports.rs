//! Thử các cổng cần canh. Mỗi cổng có một luồng riêng, để cổng im lặng không làm các cổng khác phải đợi.

use super::{Collector, Message, STAGGER, lock};
use crate::alert::Topic;
use crate::alert::watch::PortWatch;
use crate::model::{Millis, Port, now_ms};
use crate::net::port::Outcome;
use std::sync::mpsc::{Receiver, RecvTimeoutError, Sender, channel};
use std::thread;
use std::time::{Duration, Instant};

/// Một cổng đang được canh.
pub struct PortState {
    pub port: Port,
    /// Lần thử gần nhất. `None` là chưa thử, hoặc đích đang tạm dừng.
    pub latest: Option<(Millis, Outcome)>,
    /// Đã hỏng đủ lâu để tính là hỏng.
    pub is_down: bool,
    /// Từng có trả lời.
    pub answers: bool,
}

impl PortState {
    pub(super) fn new((port, answers): (Port, bool)) -> Self {
        Self { port, latest: None, is_down: false, answers }
    }
}

pub(super) struct PortProbe {
    /// Phân biệt với luồng cũ của cùng cổng này, vì kết quả của nó có thể còn trong hàng đợi.
    run: u64,
    port: Port,
    watch: PortWatch,
    /// Đĩa đã biết là cổng này từng trả lời.
    is_noted: bool,
    /// Cho thử tiếp, và nhịp giữa hai lần bắt đầu thử. Bỏ đầu này đi thì luồng thử cổng tự dừng.
    turns: Sender<Duration>,
}

impl Collector {
    pub(super) fn add_port(&mut self, id: i64, port: Port) {
        let mut is_new = false;
        self.with_target(id, |target| {
            is_new = target.ports.iter().all(|known| known.port != port);
            if is_new {
                target.ports.push(PortState::new((port, false)));
                target.ports.sort_by_key(|known| known.port);
            }
        });
        if is_new {
            let written = self.store.save_port(id, port, false);
            self.note_disk(written);
            self.watch_port(id, port, false, Duration::ZERO);
        }
    }

    pub(super) fn remove_port(&mut self, id: i64, port: Port) {
        let ports = self.probes.get_mut(&id).map(|probe| &mut probe.ports);
        let news: Vec<_> = ports.into_iter().flat_map(|ports| ports.extract_if(.., |known| known.port == port)).collect();
        for mut stopped in news {
            self.note(id, stopped.watch.stop());
        }
        self.desk.forget(id, Some(Topic::Port(port)));
        self.with_target(id, |target| target.ports.retain(|known| known.port != port));
        let written = self.store.remove_port(id, port);
        self.note_disk(written);
    }

    /// Đích vừa được đo lại thì các cổng của nó cũng được thử lại.
    pub(super) fn watch_ports(&mut self, id: i64, delay: Duration) {
        let state = lock(&self.state);
        let ports: Vec<_> =
            state.target(id).into_iter().flat_map(|target| &target.ports).map(|known| (known.port, known.answers)).collect();
        drop(state);
        for (index, (port, answers)) in ports.into_iter().enumerate() {
            self.watch_port(id, port, answers, delay + STAGGER * index as u32);
        }
    }

    fn watch_port(&mut self, id: i64, port: Port, answers: bool, delay: Duration) {
        let Some(addr) = lock(&self.state).target(id).map(|target| target.row.addr) else { return };
        // Đích đang tạm dừng thì chưa thử.
        let Some(probe) = self.probes.get_mut(&id) else { return };
        self.runs += 1;
        let run = self.runs;
        let (turns, turn) = channel();
        let _ = turns.send(delay);
        probe.ports.push(PortProbe { run, port, watch: PortWatch::new(port, answers), is_noted: answers, turns });
        let (network, inbox) = (self.network.clone(), self.inbox.clone());
        thread::spawn(move || {
            take_turns(&turn, || {
                let at = now_ms();
                let outcome = network.check(addr, port);
                let _ = inbox.send(Message::Checked { id, run, at, outcome });
            });
        });
    }

    pub(super) fn checked(&mut self, id: i64, run: u64, at: Millis, outcome: Outcome) {
        let ports = self.probes.get_mut(&id).map(|probe| &mut probe.ports);
        let Some(probe) = ports.and_then(|ports| ports.iter_mut().find(|known| known.run == run)) else { return };
        let news = probe.watch.observe(at, &outcome);
        self.desk.settle(id, at, |topic| topic == Topic::Port(probe.port) && probe.watch.is_fine());
        let _ = probe.turns.send(if probe.watch.is_suspect() { self.pace.suspect } else { self.pace.port });
        let (port, answers, is_down) = (probe.port, probe.watch.answers(), probe.watch.is_down());
        if answers && !probe.is_noted {
            let written = self.store.save_port(id, port, true);
            probe.is_noted = written.is_ok();
            self.note_disk(written);
        }
        self.with_target(id, |target| {
            if let Some(known) = target.ports.iter_mut().find(|known| known.port == port) {
                *known = PortState { port, latest: Some((at, outcome)), is_down, answers };
            }
        });
        self.note(id, news);
    }

    /// Thôi thử các cổng của một đích. `probes` là của lần đo vừa dừng.
    pub(super) fn leave_ports(&mut self, id: i64, probes: Vec<PortProbe>) {
        for mut probe in probes {
            self.note(id, probe.watch.stop());
        }
        self.with_target(id, |target| target.ports.iter_mut().for_each(|known| (known.latest, known.is_down) = (None, false)));
    }
}

/// Mỗi khi được cho phép thì đợi hết nhịp rồi thử một lần. Bên cho phép không còn nữa thì thôi ngay, dù đang đợi.
fn take_turns(turns: &Receiver<Duration>, mut check: impl FnMut()) {
    let mut started = Instant::now();
    while let Ok(pace) = turns.recv() {
        if turns.recv_timeout(pace.saturating_sub(started.elapsed())) != Err(RecvTimeoutError::Timeout) {
            return;
        }
        started = Instant::now();
        check();
    }
}
