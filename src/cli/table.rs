//! Bảng chữ và màu trong terminal.

use std::fmt::Write;

/// Màu của một ô. Màu chỉ để nhìn cho nhanh, chữ luôn nói đủ ý.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Tone {
    Plain,
    Strong,
    Muted,
    Good,
    Warning,
    Bad,
}

/// In ra cho ai: có dùng màu không, và rộng mấy cột. `None` là rộng bao nhiêu cũng được, như khi ghi vào tệp.
#[derive(Clone, Copy, Debug, Default)]
pub struct Paint {
    pub has_colour: bool,
    pub width: Option<usize>,
}

impl Paint {
    pub fn dye(self, tone: Tone, text: &str) -> String {
        let code = match tone {
            Tone::Plain => return text.to_owned(),
            Tone::Strong => "1",
            Tone::Muted => "2",
            Tone::Good => "32",
            Tone::Warning => "33",
            Tone::Bad => "31",
        };
        if self.has_colour && !text.is_empty() { format!("\x1b[{code}m{text}\x1b[0m") } else { text.to_owned() }
    }
}

/// Bỏ các ký tự điều khiển. Tên máy và tên người nhận do người ngoài đặt, và terminal làm theo những ký tự đó.
pub fn plain(text: &str) -> String {
    text.chars().filter(|letter| !letter.is_control()).collect()
}

#[derive(Clone, Copy)]
pub enum Side {
    Left,
    Right,
}

pub struct Table {
    columns: Vec<(&'static str, Side)>,
    rows: Vec<Vec<(String, Tone)>>,
    /// Các cột nhường chỗ khi màn hình hẹp, và mỗi cột hẹp nhất là bao nhiêu.
    yielding: Vec<(usize, usize)>,
}

impl Table {
    pub fn new(columns: &[(&'static str, Side)]) -> Self {
        Self { columns: columns.to_vec(), rows: Vec::new(), yielding: Vec::new() }
    }

    pub fn row<const N: usize>(&mut self, cells: [(String, Tone); N]) {
        debug_assert_eq!(N, self.columns.len());
        self.rows.push(cells.into_iter().map(|(text, tone)| (plain(&text), tone)).collect());
    }

    /// Cho `column` nhường chỗ khi màn hình hẹp, nhưng không hẹp hơn `least`. `least` là 0 thì có thể mất hẳn.
    pub fn yielding(&mut self, column: usize, least: usize) {
        self.yielding.push((column, least));
    }

    /// Thu các cột chịu nhường, rộng nhất trước, cho tới khi cả bảng vừa `screen`.
    fn squeeze(&self, widths: &mut [usize], screen: Option<usize>) {
        /// Hẹp hơn chừng này thì chữ còn lại không nói được gì.
        const USEFUL: usize = 4;
        let gaps = 2 * widths.len().saturating_sub(1);
        while screen.is_some_and(|screen| widths.iter().sum::<usize>() + gaps > screen) {
            let widest = self.yielding.iter().filter(|(column, least)| widths[*column] > *least).max_by_key(|(column, _)| widths[*column]);
            let Some((column, _)) = widest else { return };
            widths[*column] = if widths[*column] <= USEFUL { 0 } else { widths[*column] - 1 };
        }
    }

    pub fn render(&self, paint: Paint) -> String {
        let head: Vec<_> = self.columns.iter().map(|(name, _)| ((*name).to_owned(), Tone::Muted)).collect();
        let lines: Vec<_> = std::iter::once(&head).chain(&self.rows).collect();
        let length = |text: &str| text.chars().count();
        let width = |column: usize| lines.iter().map(|line| length(&line[column].0)).max().unwrap_or(0);
        let mut widths: Vec<_> = (0..self.columns.len()).map(width).collect();
        self.squeeze(&mut widths, paint.width);
        let mut out = String::new();
        for line in lines {
            let mut text = String::new();
            for (index, (cell, tone)) in line.iter().enumerate() {
                if widths[index] == 0 {
                    continue;
                }
                let cell = shorten(cell, widths[index]);
                let gap = " ".repeat(widths[index] - length(&cell));
                let dyed = paint.dye(*tone, &cell);
                let _ = match self.columns[index].1 {
                    Side::Left => write!(text, "{dyed}{gap}  "),
                    Side::Right => write!(text, "{gap}{dyed}  "),
                };
            }
            out.push_str(text.trim_end());
            out.push('\n');
        }
        out
    }
}

/// Bớt chữ ở cuối cho vừa `width` cột.
fn shorten(text: &str, width: usize) -> String {
    if text.chars().count() <= width {
        return text.to_owned();
    }
    text.chars().take(width - 1).chain(['…']).collect()
}

/// Cắt một dòng cho vừa `width` cột, không tính các mã màu.
pub fn clip(line: &str, width: usize) -> String {
    let (mut out, mut seen, mut in_code) = (String::new(), 0, false);
    for letter in line.chars() {
        let is_code = in_code || letter == '\x1b';
        if is_code {
            in_code = !letter.is_ascii_alphabetic();
        } else {
            seen += 1;
        }
        if is_code || seen <= width {
            out.push(letter);
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn columns_line_up() {
        let mut table = Table::new(&[("ĐÍCH", Side::Left), ("MS", Side::Right)]);
        table.row([("đường.vn".into(), Tone::Plain), ("7,1".into(), Tone::Plain)]);
        table.row([("a".into(), Tone::Bad), ("120,5".into(), Tone::Plain)]);
        assert_eq!(table.render(Paint::default()), "ĐÍCH         MS\nđường.vn    7,1\na         120,5\n");
        let coloured = table.render(Paint { has_colour: true, width: None });
        assert!(coloured.contains("\x1b[31ma\x1b[0m         120,5"), "màu không làm lệch cột: {coloured:?}");
    }

    #[test]
    fn long_names_give_way_on_a_narrow_screen() {
        let mut table = Table::new(&[("IP", Side::Left), ("TÊN MÁY", Side::Left), ("MS", Side::Right)]);
        table.yielding(1, 0);
        table.row([("1.1.1.1".into(), Tone::Plain), ("one.one.one.one".into(), Tone::Plain), ("7,1".into(), Tone::Plain)]);
        let at = |width| table.render(Paint { has_colour: false, width: Some(width) });
        assert_eq!(at(29), "IP       TÊN MÁY           MS\n1.1.1.1  one.one.one.one  7,1\n");
        assert_eq!(at(22), "IP       TÊN MÁY    MS\n1.1.1.1  one.one…  7,1\n");
        assert_eq!(at(16), "IP        MS\n1.1.1.1  7,1\n", "còn quá ít chỗ thì bỏ cả cột");
    }

    #[test]
    fn foreign_text_cannot_drive_the_terminal() {
        let mut table = Table::new(&[("TÊN", Side::Left)]);
        table.row([("a\x1b[2J\nb".into(), Tone::Plain)]);
        assert_eq!(table.render(Paint::default()), "TÊN\na[2Jb\n");
    }

    #[test]
    fn clipping_keeps_colours_closed() {
        assert_eq!(clip("\x1b[31mđường\x1b[0m dài", 3), "\x1b[31mđườ\x1b[0m");
        assert_eq!(clip("ngắn", 10), "ngắn");
    }
}
