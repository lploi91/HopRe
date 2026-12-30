//! So sánh đường đi ở hai thời điểm, và các truy vấn dài chạy ngoài luồng giao diện.

use crate::alert::EventRow;
use crate::format;
use crate::model::{Millis, Round, now_ms};
use crate::route::Route;
use crate::route::diff::{Row, align};
use crate::stats::{HopStats, MINUTE, Minute, Series, Tally};
use crate::store::{End, RouteRow, Store};
use crate::{tr, trf};
use anyhow::Result;
use std::collections::{HashMap, VecDeque};
use std::hash::Hash;
use std::ops::Range;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::sync::mpsc::{Receiver, Sender, channel};
use std::thread;
use std::time::{Duration, Instant};

/// Số liệu quanh một thời điểm tự chọn lấy trong chừng này về mỗi phía.
pub const AROUND: Millis = 5 * 60 * 1000;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Pick {
    /// Ngay trước và ngay sau khi đường này (theo mã trong dữ liệu) xuất hiện.
    Change(i64),
    /// Hai thời điểm bất kỳ.
    Times(Millis, Millis),
}

#[derive(Clone, Debug)]
pub struct Side {
    /// Khoảng thời gian có số liệu; không có vòng đo nào thì `stats` rỗng.
    pub from: Millis,
    pub to: Millis,
    pub route: Route,
    /// Phần tử 0 là hop 1.
    pub stats: Vec<HopStats>,
}

#[derive(Clone, Debug)]
pub struct Comparison {
    pub a: Side,
    pub b: Side,
    pub rows: Vec<Row>,
}

/// `None` khi chưa có đường nào để so sánh.
pub fn compare(store: &Store, target: i64, pick: Pick) -> Result<Option<Comparison>> {
    let routes = store.routes(target)?;
    let (a, b) = match pick {
        Pick::Change(id) => {
            let index = routes.iter().position(|row| row.id == id && !row.baseline).unwrap_or(0);
            if index == 0 {
                return Ok(None);
            }
            (at_end(store, target, &routes[index - 1], End::Tail)?, at_end(store, target, &routes[index], End::Head)?)
        }
        Pick::Times(..) if routes.is_empty() => return Ok(None),
        Pick::Times(a, b) => (around(store, target, &routes, a)?, around(store, target, &routes, b)?),
    };
    let rows = align(&a.route, &b.route);
    Ok(Some(Comparison { a, b, rows }))
}

/// Độ trễ và mất gói tới đích thay đổi thế nào. `None` nếu một bên không có số đo tới đích.
pub fn effect(comparison: &Comparison) -> Option<String> {
    let (before, after) = (arrival(&comparison.a)?, arrival(&comparison.b)?);
    let latency = match (before.0, after.0) {
        (None, None) => return Some(tr!("Đích không trả lời ở cả hai đường.", "The target answers on neither route.").into()),
        (Some(_), None) => return Some(tr!("Đích không còn trả lời.", "The target no longer answers.").into()),
        (None, Some(now)) => trf!("Đích trả lời lại, độ trễ {} ms.", "The target answers again, latency {} ms.", format::ms(now)),
        (Some(old), Some(new)) => {
            let (from, to, gap) = (format::ms(old), format::ms(new), format::ms(old.abs_diff(new)));
            // Chênh lệch nhỏ cỡ này thì hai lần đo trên cùng một đường cũng có.
            if old.abs_diff(new) < (old / 33).max(500) {
                trf!("Độ trễ tới đích gần như không đổi ({to} ms).", "Latency to the target is about the same ({to} ms).")
            } else if new > old {
                trf!("Tới đích chậm hơn {gap} ms (từ {from} lên {to} ms).", "The target is {gap} ms slower (from {from} up to {to} ms).")
            } else {
                trf!(
                    "Tới đích nhanh hơn {gap} ms (từ {from} xuống {to} ms).",
                    "The target is {gap} ms faster (from {from} down to {to} ms)."
                )
            }
        }
    };
    let (from, to) = (format::percent(before.1), format::percent(after.1));
    let loss = if from == to {
        if after.1 == 0.0 {
            tr!("Không mất gói.", "No packet loss.").into()
        } else {
            trf!("Mất gói vẫn là {to}.", "Packet loss is still {to}.")
        }
    } else if after.1 > before.1 {
        trf!("Mất gói tăng từ {from} lên {to}.", "Packet loss rose from {from} to {to}.")
    } else {
        trf!("Mất gói giảm từ {from} xuống {to}.", "Packet loss fell from {from} to {to}.")
    };
    Some(format!("{latency} {loss}"))
}

/// Độ trễ trung bình tới đích và tỉ lệ mất gói. `None` nếu không có số đo.
fn arrival(side: &Side) -> Option<(Option<u32>, f32)> {
    let end = side.stats.get(side.route.hops.len().checked_sub(1)?).filter(|stats| stats.sent > 0)?;
    Some(if side.route.reached { (end.avg_us, end.loss()) } else { (None, 1.0) })
}

fn at_end(store: &Store, target: i64, row: &RouteRow, end: End) -> Result<Side> {
    let (from, to) = row.window(end);
    Ok(Side { from, to, route: row.route.clone(), stats: store.end_stats(target, row, end)? })
}

fn around(store: &Store, target: i64, routes: &[RouteRow], at: Millis) -> Result<Side> {
    let index = routes.iter().rposition(|row| row.first <= at).unwrap_or(0);
    // Không lấy lẫn số liệu của đường liền trước hoặc liền sau.
    let from = (at - AROUND).max(routes[index].first);
    let to = routes.get(index + 1).map_or(at + AROUND, |next| (at + AROUND).min(next.first - 1));
    // Khoảng báo cho người dùng chỉ gồm phần đã đo: quanh mốc có thể chưa đo tới, hoặc chương trình đang tắt.
    let (mut tally, mut measured) = (Tally::default(), None);
    store.each_round(target, from, to, |round| {
        tally.add(round);
        measured = Some((measured.map_or(round.at, |(first, _)| first), round.at));
    })?;
    let (from, to) = measured.unwrap_or((at, at));
    Ok(Side { from, to, route: routes[index].route.clone(), stats: tally.finish() })
}

/// Một khoảng thời gian của một đích, chia thành các đoạn bằng nhau để vẽ.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Window {
    pub target: i64,
    pub from: Millis,
    /// Không tính chính thời điểm này.
    pub to: Millis,
    pub buckets: usize,
    /// Số liệu từng hop chỉ tính từ lúc này, thường là lúc đường đang dùng bắt đầu.
    pub stats_from: Millis,
}

impl Window {
    /// Độ dài của mỗi đoạn.
    pub fn step(&self) -> Millis {
        (self.to - self.from) / self.buckets as Millis
    }
}

/// Số đo trong một [`Window`].
pub struct Span {
    pub window: Window,
    pub series: Series,
    /// Có chỗ chỉ còn số đo cách nhau chừng này; 0 là còn đủ mọi vòng đo.
    pub coarsest: Millis,
    tally: Tally,
}

impl Span {
    pub fn new(window: Window) -> Self {
        Self { window, series: Series::new(window.from, window.to, window.buckets), coarsest: 0, tally: Tally::default() }
    }

    pub fn add(&mut self, round: &Round) {
        self.series.add(round);
        if self.counts(round.at) {
            self.tally.add(round);
        }
    }

    fn add_minute(&mut self, minute: &Minute) {
        self.coarsest = MINUTE;
        self.series.add_minute(minute);
        if self.counts(minute.at) {
            self.tally.add_minute(minute);
        }
    }

    fn counts(&self, at: Millis) -> bool {
        (self.window.stats_from.max(self.window.from)..self.window.to).contains(&at)
    }

    /// Phần tử 0 là hop 1.
    pub fn stats(&self) -> Vec<HopStats> {
        self.tally.finish()
    }
}

fn read_span(store: &Store, window: Window) -> Result<Span> {
    let mut span = Span::new(window);
    // Mỗi đoạn của đồ thị dài hơn một phút thì đọc từng vòng cũng không thấy gì thêm, mà lâu hơn hai chục lần.
    let by_minute = window.to - window.from >= MINUTE * window.buckets as Millis;
    each(store, window.target, &(window.from..window.to), by_minute, |measure| match measure {
        Measure::Round(round) => span.add(round),
        Measure::Minute(minute) => span.add_minute(minute),
    })?;
    Ok(span)
}

/// Một phần của lịch sử đo.
pub enum Measure<'a> {
    Round(&'a Round),
    Minute(&'a Minute),
}

/// Đọc lần lượt mọi số đo trong khoảng, cũ trước, không phần nào bị tính hai lần. `by_minute` là dùng bản tóm tắt
/// theo phút ở mọi chỗ đã có; nếu không thì chỉ dùng nó ở chỗ không còn số đo chi tiết.
pub fn each(store: &Store, target: i64, range: &Range<Millis>, by_minute: bool, mut visit: impl FnMut(Measure)) -> Result<()> {
    let detail_from = detail_from(store, target, range.start, by_minute)?.clamp(range.start, range.end);
    store.each_minute(target, range.start, detail_from - 1, |minute| visit(Measure::Minute(minute)))?;
    store.each_round(target, detail_from, range.end - 1, |round| visit(Measure::Round(round)))
}

/// Mọi thứ cần đọc để dựng hình của một đích.
pub struct Reading {
    /// Lúc đọc.
    pub at: Millis,
    pub span: Span,
    /// Những sự việc có dính tới khoảng này.
    pub events: Vec<EventRow>,
}

pub fn read_all(store: &Store, window: Window) -> Result<Reading> {
    let events = store.events(window.target, window.from, window.to - 1)?;
    Ok(Reading { at: now_ms(), span: read_span(store, window)?, events })
}

/// Từ lúc này thì đọc từng vòng đo, trước đó đọc bản tóm tắt theo phút.
fn detail_from(store: &Store, target: i64, from: Millis, by_minute: bool) -> Result<Millis> {
    let Some(summarized) = store.summarized_until(target, now_ms())? else { return Ok(from) };
    if by_minute {
        return Ok(summarized);
    }
    // Vòng đo chi tiết cũ nhất có thể nằm giữa phút; cả phút đó lấy từ bản tóm tắt để không tính hai lần.
    let whole_minute = |at: Millis| -(-at).div_euclid(MINUTE) * MINUTE;
    Ok(store.oldest_round(target)?.map_or(summarized, |oldest| whole_minute(oldest).min(summarized)))
}

/// Đọc lịch sử ở luồng nền, để khoảng một tháng cũng không làm khựng cửa sổ.
pub struct History {
    path: PathBuf,
    /// Câu trả lời cũ hơn mức này thì hỏi lại, vì có thể đã có số đo mới.
    keep: Duration,
    /// Mỗi đích một chỗ, để trang so sánh đọc được nhiều đích một lúc.
    spans: Reader<i64, Window, Span>,
    comparisons: Reader<(), (i64, Pick), Option<Comparison>>,
    /// Có luồng riêng, để đọc cả tháng cho một hình không làm đồ thị trên cửa sổ phải đợi.
    pictures: Reader<i64, Window, Reading>,
}

impl History {
    /// `wake` được gọi mỗi khi có câu trả lời mới.
    pub fn start(path: &Path, wake: impl Fn() + Send + Sync + 'static) -> Result<Self> {
        let wake: Arc<dyn Fn() + Send + Sync> = Arc::new(wake);
        Ok(Self {
            path: path.to_owned(),
            keep: Duration::from_secs(10),
            spans: Reader::start(path, wake.clone(), read_span)?,
            comparisons: Reader::start(path, wake.clone(), |store, (target, pick)| compare(store, target, pick))?,
            pictures: Reader::start(path, wake, read_all)?,
        })
    }

    /// Tệp lịch sử, cho việc cần kết nối riêng.
    pub fn path(&self) -> &Path {
        &self.path
    }

    /// Nhờ đọc số đo để vẽ lên cửa sổ. Gọi mỗi lần vẽ, câu trả lời lấy bằng [`Self::span`].
    pub fn ask(&mut self, window: Window) {
        self.spans.ask(window.target, window, self.keep);
    }

    /// Trong lúc đợi số đo của `window` thì trả về lần đọc trước của đích này, nếu cùng độ dài.
    pub fn span(&self, window: Window) -> Option<&Result<Span, String>> {
        let (read, answer) = self.spans.latest(window.target)?;
        (read.to - read.from == window.to - window.from).then_some(answer)
    }

    /// Như [`Self::ask`], cho hình xuất ra.
    pub fn ask_picture(&mut self, window: Window) {
        self.pictures.ask(window.target, window, self.keep);
    }

    /// Số đo của đúng khoảng này, chưa đọc xong thì chưa có gì.
    pub fn picture(&self, window: Window) -> Option<&Result<Reading, String>> {
        let (read, answer) = self.pictures.latest(window.target)?;
        (*read == window).then_some(answer)
    }

    /// Trong lúc đợi thì trả về lần so sánh trước của cùng đích.
    pub fn comparison(&mut self, target: i64, pick: Pick) -> Option<&Result<Option<Comparison>, String>> {
        self.comparisons.ask((), (target, pick), self.keep);
        let ((read, _), answer) = self.comparisons.latest(())?;
        (*read == target).then_some(answer)
    }
}

/// Câu trả lời không ai hỏi tới trong chừng này thì bỏ, vì mỗi câu có thể chiếm nửa MB.
const FORGET: Duration = Duration::from_secs(60);

/// Một luồng trả lời một loại câu hỏi bằng kết nối riêng tới cơ sở dữ liệu. `S` là chỗ cần câu trả lời: các chỗ khác
/// nhau được trả lời lần lượt, còn trong một chỗ thì chỉ câu hỏi sau cùng đáng trả lời.
struct Reader<S, Q, A> {
    ask: Sender<(S, Q)>,
    answers: Receiver<(S, Q, Result<A, String>)>,
    slots: HashMap<S, Slot<Q, A>>,
}

struct Slot<Q, A> {
    asked: Option<(Q, Instant)>,
    used: Instant,
    latest: Option<(Q, Result<A, String>)>,
}

impl<S: Copy + Eq + Hash + Send + 'static, Q: Copy + PartialEq + Send + 'static, A: Send + 'static> Reader<S, Q, A> {
    fn start(path: &Path, wake: Arc<dyn Fn() + Send + Sync>, read: impl Fn(&Store, Q) -> Result<A> + Send + 'static) -> Result<Self> {
        let store = Store::open(path)?;
        let (ask, questions) = channel::<(S, Q)>();
        let (reply, answers) = channel();
        thread::Builder::new().name("doc-lich-su".into()).spawn(move || {
            let mut waiting: VecDeque<(S, Q)> = VecDeque::new();
            loop {
                if waiting.is_empty() {
                    let Ok(first) = questions.recv() else { return };
                    waiting.push_back(first);
                }
                // Kéo một mốc sinh ra hàng chục câu hỏi mỗi giây; câu sau thay câu trước của cùng một chỗ.
                for (slot, question) in questions.try_iter() {
                    match waiting.iter_mut().find(|(waiting, _)| *waiting == slot) {
                        Some((_, older)) => *older = question,
                        None => waiting.push_back((slot, question)),
                    }
                }
                let Some((slot, question)) = waiting.pop_front() else { continue };
                let answer = read(&store, question).map_err(|error| format!("{error:#}"));
                if reply.send((slot, question, answer)).is_err() {
                    return;
                }
                wake();
            }
        })?;
        Ok(Self { ask, answers, slots: HashMap::new() })
    }

    /// Hỏi lại nếu câu hỏi đã khác, hoặc câu trả lời đã cũ hơn `keep`.
    fn ask(&mut self, slot: S, question: Q, keep: Duration) {
        for (slot, question, answer) in self.answers.try_iter() {
            if let Some(slot) = self.slots.get_mut(&slot) {
                slot.latest = Some((question, answer));
            }
        }
        self.slots.retain(|_, slot| slot.used.elapsed() < FORGET);
        let kept = self.slots.entry(slot).or_insert_with(|| Slot { asked: None, used: Instant::now(), latest: None });
        kept.used = Instant::now();
        if !kept.asked.is_some_and(|(last, at)| last == question && at.elapsed() < keep) {
            kept.asked = Some((question, Instant::now()));
            // Chỉ hỏng khi luồng đọc đã chết; khi đó giữ nguyên câu trả lời cũ.
            let _ = self.ask.send((slot, question));
        }
    }

    fn latest(&self, slot: S) -> Option<&(Q, Result<A, String>)> {
        self.slots.get(&slot)?.latest.as_ref()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::alert::Topic;
    use crate::route::diff::RowKind;
    use crate::route::testing::{DEST, ip, round, route};

    const MINUTE: Millis = 60_000;

    /// Đường "1 2 D" trong 30 phút đầu, rồi "1 7 8 D" mất gói một nửa trong 30 phút sau. 10 giây một vòng.
    fn two_routes() -> (tempfile::TempDir, Store, i64) {
        let dir = tempfile::tempdir().unwrap();
        let mut store = Store::open(&dir.path().join("history.db")).unwrap();
        let target = store.add_target("a", DEST, 2500).unwrap();
        let text = |at| match (at < 30 * MINUTE, at % 20_000 == 0) {
            (true, _) => "1 2 D",
            (false, true) => "1 7 8 D",
            (false, false) => "1 7 8 *",
        };
        let batch: Vec<_> = (0..60 * MINUTE).step_by(10_000).map(|at| (target, Arc::new(round(at, text(at))))).collect();
        store.add_rounds(&batch).unwrap();
        store.add_route(target, 0, 30 * MINUTE - 10_000, true, &route("1 2 D")).unwrap();
        store.add_route(target, 30 * MINUTE, 60 * MINUTE - 10_000, false, &route("1 7 8 D")).unwrap();
        (dir, store, target)
    }

    #[test]
    fn comparison_around_a_change() {
        let (_dir, store, target) = two_routes();
        let change = store.routes(target).unwrap()[1].id;
        let c = compare(&store, target, Pick::Change(change)).unwrap().unwrap();
        assert_eq!((c.a.route, c.b.route), (route("1 2 D"), route("1 7 8 D")));
        assert_eq!((c.a.from, c.a.to), (20 * MINUTE - 10_000, 30 * MINUTE - 10_000));
        assert_eq!((c.b.from, c.b.to), (30 * MINUTE, 40 * MINUTE));
        assert_eq!((c.a.stats[2].sent, c.a.stats[2].lost), (61, 0));
        assert_eq!((c.b.stats[3].sent, c.b.stats[3].lost), (61, 30));
        let kinds: Vec<_> = c.rows.iter().map(|r| r.kind).collect();
        assert_eq!(kinds, [RowKind::Same, RowKind::Changed, RowKind::Added, RowKind::Same]);
    }

    #[test]
    fn comparison_between_two_times() {
        let (_dir, store, target) = two_routes();
        let c = compare(&store, target, Pick::Times(10 * MINUTE, 31 * MINUTE)).unwrap().unwrap();
        assert_eq!((c.a.from, c.a.to), (5 * MINUTE, 15 * MINUTE));
        assert_eq!((c.b.from, c.b.to), (30 * MINUTE, 36 * MINUTE), "không lấy lẫn số liệu của đường trước");
        assert_eq!(c.b.route, route("1 7 8 D"));
    }

    #[test]
    fn window_of_a_mark_covers_only_what_was_measured() {
        let (_dir, store, target) = two_routes();
        let c = compare(&store, target, Pick::Times(2 * MINUTE, 58 * MINUTE)).unwrap().unwrap();
        assert_eq!((c.a.from, c.a.to), (0, 7 * MINUTE));
        assert_eq!((c.b.from, c.b.to), (53 * MINUTE, 60 * MINUTE - 10_000), "sau đó chưa đo vòng nào");
    }

    #[test]
    fn mark_in_an_outage_counts_the_loss() {
        let (_dir, mut store, target) = two_routes();
        // Rớt mạng thì vẫn đo, nhưng không vòng nào cho biết đường còn dùng hay không.
        let outage: Vec<_> = (60..70).map(|minute| (target, Arc::new(round(minute * MINUTE, "* * * *")))).collect();
        store.add_rounds(&outage).unwrap();
        let c = compare(&store, target, Pick::Times(10 * MINUTE, 67 * MINUTE)).unwrap().unwrap();
        assert_eq!((c.b.from, c.b.to), (62 * MINUTE, 69 * MINUTE));
        assert_eq!((c.b.stats[3].sent, c.b.stats[3].lost), (8, 8));
    }

    #[test]
    fn times_before_the_first_route_use_the_first_route() {
        let (_dir, store, target) = two_routes();
        let c = compare(&store, target, Pick::Times(-99 * MINUTE, 59 * MINUTE)).unwrap().unwrap();
        assert_eq!(c.a.route, route("1 2 D"));
        assert_eq!(c.a.stats, []);
    }

    #[test]
    fn nothing_to_compare() {
        let (_dir, store, target) = two_routes();
        assert!(compare(&store, target + 1, Pick::Times(0, 1)).unwrap().is_none());
        assert!(compare(&store, target, Pick::Change(999)).unwrap().is_none());
        let baseline = store.routes(target).unwrap()[0].id;
        assert!(compare(&store, target, Pick::Change(baseline)).unwrap().is_none());
    }

    /// Hỏi lại cho tới khi vừa ý, như giao diện vẽ lại nhiều lần.
    fn until<T>(what: &str, mut attempt: impl FnMut() -> Option<T>) -> T {
        let deadline = Instant::now() + Duration::from_secs(5);
        loop {
            if let Some(found) = attempt() {
                return found;
            }
            assert!(Instant::now() < deadline, "đợi mãi không thấy: {what}");
            thread::sleep(Duration::from_millis(2));
        }
    }

    #[test]
    fn long_span_is_read_in_the_background() {
        let (dir, _store, target) = two_routes();
        let (woken, wakes) = channel();
        let mut history = History::start(&dir.path().join("history.db"), move || {
            let _ = woken.send(());
        })
        .unwrap();
        let window = Window { target, from: 0, to: 60 * MINUTE, buckets: 60, stats_from: 30 * MINUTE };
        assert!(look(&mut history, window).is_none(), "không được bắt giao diện đợi");
        wakes.recv_timeout(Duration::from_secs(5)).unwrap();
        let span = look(&mut history, window).unwrap().as_ref().unwrap();
        assert_eq!(span.window, window);
        assert!(span.series.destination.iter().all(|bucket| bucket.sent == 6));
        let stats = span.stats();
        assert_eq!((stats.len(), stats[3].sent, stats[3].lost), (4, 180, 90), "chỉ tính từ khi đổi đường");
    }

    fn read(store: &Store, target: i64, from: Millis, to: Millis, buckets: usize) -> Span {
        read_span(store, Window { target, from, to, buckets, stats_from: from }).unwrap()
    }

    fn sent(span: &Span) -> Vec<u32> {
        span.series.destination.iter().map(|bucket| bucket.sent).collect()
    }

    #[test]
    fn long_window_is_read_from_the_summary() {
        let (_dir, mut store, target) = two_routes();
        let (exact, exact_stats) = (sent(&read(&store, target, 0, 60 * MINUTE, 6)), read(&store, target, 0, 60 * MINUTE, 6).stats());
        store.summarize(50 * MINUTE).unwrap();
        // Số đo chi tiết đã bị xoá vẫn phải hiện, còn phần chưa tóm tắt thì lấy từ số đo chi tiết.
        store.prune(40 * MINUTE).unwrap();
        let span = read(&store, target, 0, 60 * MINUTE, 6);
        assert_eq!(sent(&span), exact, "không thiếu và không tính hai lần");
        let summary = |stats: &[HopStats]| stats.iter().map(|hop| (hop.sent, hop.lost, hop.avg_us)).collect::<Vec<_>>();
        assert_eq!(summary(&span.stats()), summary(&exact_stats));
        assert_eq!(span.coarsest, MINUTE);
    }

    #[test]
    fn short_window_prefers_the_detail() {
        let (_dir, mut store, target) = two_routes();
        store.summarize(60 * MINUTE).unwrap();
        let span = read(&store, target, 0, 10 * MINUTE, 60);
        assert_eq!(sent(&span), [1; 60]);
        assert_eq!(span.coarsest, 0);
    }

    #[test]
    fn old_short_window_falls_back_to_the_summary() {
        let (_dir, mut store, target) = two_routes();
        store.summarize(60 * MINUTE).unwrap();
        store.prune(5 * MINUTE + 30_000).unwrap();
        // Mỗi đoạn 10 giây: 6 phút đầu chỉ còn tóm tắt, mỗi phút một điểm; từ đó về sau còn đủ số đo chi tiết.
        let span = read(&store, target, 0, 10 * MINUTE, 60);
        let (old, recent) = (&sent(&span)[..36], &sent(&span)[36..]);
        assert_eq!(old.iter().filter(|sent| **sent == 6).count(), 6, "{old:?}");
        assert_eq!(old.iter().sum::<u32>(), 36);
        assert_eq!(recent, [1; 24]);
        assert_eq!(span.coarsest, MINUTE);
    }

    /// Đồng hồ của máy từng chạy sai về phía trước, nay đã được chỉnh lại.
    #[test]
    fn summary_from_the_future_does_not_hide_new_measurements() {
        let dir = tempfile::tempdir().unwrap();
        let mut store = Store::open(&dir.path().join("history.db")).unwrap();
        let target = store.add_target("a", DEST, 2500).unwrap();
        let now = now_ms() / MINUTE * MINUTE;
        let measured =
            |from: Millis, to: Millis| -> Vec<_> { (from..to).step_by(10_000).map(|at| (target, Arc::new(round(at, "1 D")))).collect() };
        store.add_rounds(&measured(now + 120 * MINUTE, now + 130 * MINUTE)).unwrap();
        store.summarize(now + 130 * MINUTE).unwrap();
        store.add_rounds(&measured(now - 30 * MINUTE, now)).unwrap();
        assert_eq!(sent(&read(&store, target, now - 60 * MINUTE, now, 6)), [0, 0, 0, 60, 60, 60]);
    }

    #[test]
    fn summary_before_the_route_in_use_is_left_out_of_its_numbers() {
        let (_dir, mut store, target) = two_routes();
        store.summarize(60 * MINUTE).unwrap();
        let window = Window { target, from: 0, to: 60 * MINUTE, buckets: 6, stats_from: 30 * MINUTE };
        let stats = read_span(&store, window).unwrap().stats();
        assert_eq!((stats.len(), stats[3].sent, stats[3].lost), (4, 180, 90));
    }

    fn look(history: &mut History, window: Window) -> Option<&Result<Span, String>> {
        history.ask(window);
        history.span(window)
    }

    fn picture(history: &mut History, window: Window) -> Option<&Reading> {
        history.ask_picture(window);
        history.picture(window).map(|reading| reading.as_ref().unwrap())
    }

    #[test]
    fn previous_span_stays_until_the_next_one_arrives() {
        let (dir, _store, target) = two_routes();
        let mut history = History::start(&dir.path().join("history.db"), || ()).unwrap();
        let first = Window { target, from: 0, to: 30 * MINUTE, buckets: 30, stats_from: 0 };
        until("lần đọc đầu", || look(&mut history, first).map(|_| ()));
        let next = Window { from: MINUTE, to: 31 * MINUTE, ..first };
        assert_eq!(look(&mut history, next).unwrap().as_ref().unwrap().window, first);
        until("lần đọc sau", || look(&mut history, next).filter(|span| span.as_ref().unwrap().window == next).map(|_| ()));
        assert!(look(&mut history, Window { to: 61 * MINUTE, ..next }).is_none(), "khác độ dài thì không vẽ tạm được");
        assert!(look(&mut history, Window { target: target + 1, ..next }).is_none(), "không lẫn sang đích khác");
    }

    #[test]
    fn dragging_a_mark_ends_with_the_last_position() {
        let (dir, _store, target) = two_routes();
        let mut history = History::start(&dir.path().join("history.db"), || ()).unwrap();
        for step in 0..200 {
            history.comparison(target, Pick::Times(0, step * 1000));
        }
        let last = Pick::Times(10 * MINUTE, 40 * MINUTE);
        let routes = until("so sánh cuối", || {
            let comparison = history.comparison(target, last)?.as_ref().unwrap().as_ref()?;
            (comparison.b.to == 45 * MINUTE).then(|| (comparison.a.route.clone(), comparison.b.route.clone()))
        });
        assert_eq!(routes, (route("1 2 D"), route("1 7 8 D")));
        assert!(history.comparison(target + 1, last).is_none(), "không lẫn sang đích khác");
    }

    #[test]
    fn same_question_is_asked_again_once_the_answer_is_old() {
        let (dir, mut store, target) = two_routes();
        let mut history = History::start(&dir.path().join("history.db"), || ()).unwrap();
        let window = Window { target, from: 0, to: 120 * MINUTE, buckets: 2, stats_from: 0 };
        let sent = |history: &mut History| Some(look(history, window)?.as_ref().unwrap().series.destination[1].sent);
        until("lần đọc đầu", || sent(&mut history));
        store.add_rounds(&[(target, Arc::new(round(90 * MINUTE, "1 7 8 D")))]).unwrap();
        for _ in 0..20 {
            assert_eq!(sent(&mut history), Some(0), "câu trả lời còn mới thì không đọc lại đĩa");
            thread::sleep(Duration::from_millis(1));
        }
        history.keep = Duration::ZERO;
        until("số đo mới", || sent(&mut history).filter(|sent| *sent == 1));
    }

    #[test]
    fn several_targets_are_read_side_by_side() {
        let (dir, mut store, first) = two_routes();
        let second = store.add_target("web", ip(9), 1000).unwrap();
        store.add_rounds(&[(second, Arc::new(round(MINUTE, "1 D")))]).unwrap();
        let outage =
            |id, target, first| EventRow { id, target, topic: Topic::Ping, first, last: Some(first), cut: false, detail: String::new() };
        store.save_events(&[outage(1, first, MINUTE), outage(2, second, MINUTE), outage(3, first, 24 * 60 * MINUTE)]).unwrap();
        let mut history = History::start(&dir.path().join("history.db"), || ()).unwrap();
        let window = |target| Window { target, from: 0, to: 60 * MINUTE, buckets: 60, stats_from: 0 };
        let sent = |answer: Option<&Result<Span, String>>| answer.map(|span| span.as_ref().unwrap().stats()[0].sent);
        let both = until("cả hai đích", || Some((sent(look(&mut history, window(first)))?, sent(look(&mut history, window(second)))?)));
        assert_eq!(both, (360, 1));
        let day = Window { to: 24 * 60 * MINUTE, buckets: 24, ..window(first) };
        assert!(picture(&mut history, day).is_none());
        let (sent_in_day, events) = until("số đo cho hình", || {
            picture(&mut history, day)
                .map(|reading| (reading.span.stats()[0].sent, reading.events.iter().map(|e| e.id).collect::<Vec<_>>()))
        });
        assert_eq!((sent_in_day, events), (360, vec![1]), "có cả sự việc của riêng đích đó");
        assert_eq!(sent(look(&mut history, window(first))), Some(360), "hình cần khoảng khác, đồ thị trên cửa sổ không bị ảnh hưởng");
        let moved = Window { from: MINUTE, to: day.to + MINUTE, ..day };
        assert!(picture(&mut history, moved).is_none(), "hình không vẽ tạm bằng số đo của khoảng khác");
    }

    #[test]
    fn only_the_last_question_of_a_place_is_answered() {
        let (dir, _store, _) = two_routes();
        let (release, held) = channel::<()>();
        let read = move |_: &Store, question: u32| {
            held.recv().unwrap();
            Ok(question)
        };
        let mut reader: Reader<char, u32, u32> = Reader::start(&dir.path().join("history.db"), Arc::new(|| ()), read).unwrap();
        reader.ask('a', 1, FORGET);
        // Đợi luồng đọc nhận câu đầu, rồi hỏi dồn trong lúc nó còn bận.
        thread::sleep(Duration::from_millis(30));
        for (slot, question) in [('a', 2), ('b', 10), ('a', 3), ('b', 11), ('a', 4)] {
            reader.ask(slot, question, FORGET);
        }
        (0..3).for_each(|_| release.send(()).unwrap());
        let answers: Vec<_> = (0..3).map(|_| reader.answers.recv_timeout(Duration::from_secs(5)).unwrap()).collect();
        assert_eq!(answers.iter().map(|(slot, question, _)| (*slot, *question)).collect::<Vec<_>>(), [('a', 1), ('a', 4), ('b', 11)]);
        assert!(reader.answers.recv_timeout(Duration::from_millis(50)).is_err());
    }
}
