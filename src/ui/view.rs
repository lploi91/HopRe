//! Lấy số đo và đường đi của khoảng đang xem ở đâu.

use crate::history::{History, Span, Window};
use crate::model::Millis;
use crate::monitor::{RECENT, Target};
use std::ops::Deref;

pub use crate::report::route_at;

/// Số đo vừa tính từ bộ nhớ, hoặc đã đọc từ đĩa.
pub enum Source<'a> {
    Memory(Box<Span>),
    Disk(&'a Span),
}

impl Deref for Source<'_> {
    type Target = Span;
    fn deref(&self) -> &Span {
        match self {
            Self::Memory(span) => span,
            Self::Disk(span) => span,
        }
    }
}

/// Bộ nhớ có đủ mọi số đo của khoảng gần đây, kể cả những vòng chưa ghi xuống đĩa.
fn is_recent(window: &Window, now: Millis) -> bool {
    window.from >= now - RECENT
}

/// Gọi trước [`span`] mỗi lần vẽ, để số đo cũ được đọc dần ở luồng khác.
pub fn ask(window: Window, now: Millis, history: &mut History) {
    if !is_recent(&window, now) {
        history.ask(window);
    }
}

/// `None` là còn đang đọc.
pub fn span<'a>(target: &Target, window: Window, now: Millis, history: &'a History) -> Option<Result<Source<'a>, &'a str>> {
    if is_recent(&window, now) {
        let mut span = Box::new(Span::new(window));
        target.recent.iter().for_each(|round| span.add(round));
        return Some(Ok(Source::Memory(span)));
    }
    history.span(window).map(|answer| answer.as_ref().map(Source::Disk).map_err(String::as_str))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::route::testing::route;
    use crate::store::RouteRow;

    #[test]
    fn route_in_use_at_a_moment() {
        let row = |id, first| RouteRow { id, first, last: first + 1, baseline: id == 1, route: route("1 D") };
        let rows = [row(1, 1000), row(2, 5000)];
        let id = |at| route_at(&rows, at).map(|row| row.id);
        assert_eq!([id(0), id(1000), id(4999), id(5000), id(9000)], [Some(1), Some(1), Some(1), Some(2), Some(2)]);
        assert_eq!(route_at(&[], 5), None);
    }
}
