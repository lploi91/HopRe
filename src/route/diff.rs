//! Căn hai đường đi cạnh nhau.

use super::{Route, RouteHop};
use crate::{tr, trf};
use std::cmp::Ordering;
use std::collections::BTreeSet;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum RowKind {
    Same,
    Changed,
    Added,
    Removed,
    /// Ít nhất một bên im lặng nên không kết luận được.
    Unknown,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Row {
    pub kind: RowKind,
    /// Chỉ số hop ở đường cũ, bắt đầu từ 0.
    pub old: Option<usize>,
    pub new: Option<usize>,
}

/// Xếp hai hop cạnh nhau thì là loại gì và "tốn" bao nhiêu.
fn pair(old: &RouteHop, new: &RouteHop) -> (RowKind, u32) {
    match (old.addr, new.addr) {
        (None, None) => (RowKind::Unknown, 1),
        (None, _) | (_, None) => (RowKind::Unknown, 6),
        _ if old.addresses().any(|a| new.addresses().any(|b| a == b)) => (RowKind::Same, 0),
        _ => (RowKind::Changed, 10),
    }
}

/// "Tốn" bao nhiêu khi coi hop này là bị thêm vào hoặc bớt đi.
fn alone(hop: &RouteHop) -> u32 {
    if hop.addr.is_some() { 10 } else { 7 }
}

/// Căn theo địa chỉ chứ không theo số thứ tự, bằng cách tìm chuỗi sửa đổi rẻ nhất biến đường cũ
/// thành đường mới. Nhờ vậy khi có một hop chen vào, các hop phía sau vẫn được nhận ra là giống nhau.
pub fn align(old: &Route, new: &Route) -> Vec<Row> {
    let (old, new) = (&old.hops, &new.hops);
    let mut cost = vec![vec![0; new.len() + 1]; old.len() + 1];
    for i in 0..=old.len() {
        for j in 0..=new.len() {
            let removed = (i > 0).then(|| cost[i - 1][j] + alone(&old[i - 1]));
            let added = (j > 0).then(|| cost[i][j - 1] + alone(&new[j - 1]));
            let paired = (i > 0 && j > 0).then(|| cost[i - 1][j - 1] + pair(&old[i - 1], &new[j - 1]).1);
            cost[i][j] = [removed, added, paired].into_iter().flatten().min().unwrap_or(0);
        }
    }
    let mut rows = Vec::new();
    let (mut i, mut j) = (old.len(), new.len());
    while i > 0 || j > 0 {
        // Đi từ cuối về đầu. Khi hoà thì ưu tiên thêm/bớt, để các hop bị thay được ghép cặp từ phía trước.
        if j > 0 && cost[i][j] == cost[i][j - 1] + alone(&new[j - 1]) {
            j -= 1;
            rows.push(Row { kind: RowKind::Added, old: None, new: Some(j) });
        } else if i > 0 && cost[i][j] == cost[i - 1][j] + alone(&old[i - 1]) {
            i -= 1;
            rows.push(Row { kind: RowKind::Removed, old: Some(i), new: None });
        } else {
            i -= 1;
            j -= 1;
            rows.push(Row { kind: pair(&old[i], &new[j]).0, old: Some(i), new: Some(j) });
        }
    }
    rows.reverse();
    rows
}

/// Hai đường khác nhau ở đâu, ví dụ `Khác ở hop 2–3, dài hơn 1 hop`.
pub fn difference(old: &Route, new: &Route, rows: &[Row]) -> String {
    let differs = |row: &&Row| matches!(row.kind, RowKind::Changed | RowKind::Added | RowKind::Removed);
    let numbers: BTreeSet<usize> = rows.iter().filter(differs).filter_map(|row| row.new.or(row.old)).map(|hop| hop + 1).collect();
    let (before, after) = (old.hops.len(), new.hops.len());
    if numbers.is_empty() {
        return trf!("Hai đường giống nhau, cùng {after} hop", "Both routes are the same, {after} hops each");
    }
    let length = match after.cmp(&before) {
        Ordering::Greater => tr!(format!("dài hơn {} hop", after - before), format!("longer by {}", hops(after - before))),
        Ordering::Less => tr!(format!("ngắn hơn {} hop", before - after), format!("shorter by {}", hops(before - after))),
        Ordering::Equal => trf!("vẫn {after} hop", "still {after} hops"),
    };
    trf!("Khác ở hop {}, {length}", "Different at hop {}, {length}", ranges(&numbers))
}

/// Tiếng Anh thêm `s` khi nhiều hơn một.
fn hops(count: usize) -> String {
    if count == 1 { "1 hop".into() } else { format!("{count} hops") }
}

/// `2–4, 7` cho 2, 3, 4 và 7.
fn ranges(numbers: &BTreeSet<usize>) -> String {
    let starts = numbers.iter().filter(|n| !numbers.contains(&(*n - 1)));
    let range = |start: &usize| {
        let end = (*start..).take_while(|n| numbers.contains(n)).last().unwrap_or(*start);
        if end == *start { start.to_string() } else { format!("{start}–{end}") }
    };
    starts.map(range).collect::<Vec<_>>().join(", ")
}

#[cfg(test)]
mod tests {
    use super::super::testing::route;
    use super::RowKind::*;
    use super::*;

    fn rows(old: &str, new: &str) -> Vec<(RowKind, Option<usize>, Option<usize>)> {
        align(&route(old), &route(new)).into_iter().map(|r| (r.kind, r.old, r.new)).collect()
    }

    #[test]
    fn identical_routes_are_all_same() {
        assert_eq!(rows("1 2 D", "1 2 D"), [(Same, Some(0), Some(0)), (Same, Some(1), Some(1)), (Same, Some(2), Some(2))]);
    }

    #[test]
    fn inserted_hop_keeps_the_rest_same() {
        assert_eq!(
            rows("1 2 3 D", "1 7 2 3 D"),
            [
                (Same, Some(0), Some(0)),
                (Added, None, Some(1)),
                (Same, Some(1), Some(2)),
                (Same, Some(2), Some(3)),
                (Same, Some(3), Some(4)),
            ]
        );
    }

    #[test]
    fn removed_hop() {
        assert_eq!(rows("1 2 D", "1 D"), [(Same, Some(0), Some(0)), (Removed, Some(1), None), (Same, Some(2), Some(1))]);
    }

    #[test]
    fn replaced_hop_is_changed() {
        assert_eq!(rows("1 2 D", "1 7 D")[1], (Changed, Some(1), Some(1)));
    }

    #[test]
    fn replaced_and_inserted_hops_pair_up_from_the_front() {
        assert_eq!(rows("1 2 D", "1 7 8 D")[1..3], [(Changed, Some(1), Some(1)), (Added, None, Some(2))]);
    }

    #[test]
    fn silent_side_is_unknown() {
        assert_eq!(rows("1 * 3 D", "1 2 3 D")[1], (Unknown, Some(1), Some(1)));
        assert_eq!(rows("1 2 3 D", "1 * 3 D")[1], (Unknown, Some(1), Some(1)));
        assert_eq!(rows("1 * 3 D", "1 * 3 D")[1], (Unknown, Some(1), Some(1)));
    }

    #[test]
    fn load_balanced_hop_matches_any_address() {
        assert_eq!(rows("1 2|7 D", "1 7 D")[1], (Same, Some(1), Some(1)));
    }

    #[test]
    fn empty_routes() {
        assert_eq!(rows("", ""), []);
        assert_eq!(rows("", "1"), [(Added, None, Some(0))]);
    }

    fn describe(old: &str, new: &str) -> String {
        let (old, new) = (route(old), route(new));
        difference(&old, &new, &align(&old, &new))
    }

    #[test]
    fn difference_names_the_hops() {
        assert_eq!(describe("1 2 3 D", "1 7 3 D"), "Khác ở hop 2, vẫn 4 hop");
        assert_eq!(describe("1 2 3 D", "1 7 8 D"), "Khác ở hop 2–3, vẫn 4 hop");
        assert_eq!(describe("1 2 3 D", "1 2 7 3 D"), "Khác ở hop 3, dài hơn 1 hop");
        assert_eq!(describe("1 2 3 4 D", "1 4 D"), "Khác ở hop 2–3, ngắn hơn 2 hop");
        assert_eq!(describe("1 2 3 4 5 D", "1 7 3 8 5 D"), "Khác ở hop 2, 4, vẫn 6 hop");
        assert_eq!(describe("1 2 D", "1 2 D"), "Hai đường giống nhau, cùng 3 hop");
        assert_eq!(describe("1 * 3 D", "1 2 3 D"), "Hai đường giống nhau, cùng 4 hop", "hop im lặng không phải là khác");
    }
}
