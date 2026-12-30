//! Báo cáo dạng HTML: một tệp duy nhất, mở bằng trình duyệt nào cũng được, không cần mạng.

use super::Source;
use crate::alert::Topic;
use crate::format::{self, Scale, capitalized};
use crate::history::{self, Reading, Window};
use crate::model::Millis;
use crate::route::Route;
use crate::route::diff::{RowKind, align};
use crate::stats::{Bucket, HopStats, MINUTE, carried_loss};
use crate::store::{RouteRow, Store};
use crate::{AUTHOR_PAGE, NAME, report};
use anyhow::Result;
use std::fmt::{Display, Write};
use std::net::IpAddr;
use std::ops::Range;

/// Mỗi đồ thị có nhiều nhất chừng này cột.
const MOST_BARS: usize = 600;

const STYLE: &str = "
:root{color-scheme:light;--ink:#1b1f23;--muted:#5c6670;--line:#d9dee3;--latency:#257de0;--loss:#c5283d;--detour:#b87400}
body{font:15px/1.5 system-ui,'Segoe UI',sans-serif;color:var(--ink);background:#fff;max-width:1100px;margin:32px auto;padding:0 20px}
h1{font-size:27px;line-height:1.2;margin:0 0 4px}h2{font-size:22px;margin:40px 0 4px;padding-top:20px;border-top:1px solid var(--line)}
h3{font-size:16px;margin:26px 0 8px}p{margin:4px 0}.muted,footer{color:var(--muted)}.verdict{font-size:17px;font-weight:600;margin:12px 0}
.wide{overflow-x:auto}table{border-collapse:collapse;font-variant-numeric:tabular-nums}
th{font-weight:600;color:var(--muted);text-align:left}th,td{padding:4px 14px 4px 0;border-bottom:1px solid var(--line);vertical-align:top}
.n{text-align:right}.bad{color:var(--loss);font-weight:700}svg{display:block;width:100%;height:auto}rect{shape-rendering:crispEdges}svg text{font-size:12px;fill:var(--muted)}
.avg{fill:var(--latency)}.span{fill:var(--latency);opacity:.3}.lost{fill:var(--loss)}.grid{stroke:var(--line)}
.change{stroke:var(--detour);stroke-width:2;stroke-dasharray:5 3}.hit{fill:transparent}.hit:hover{fill:#1b1f2322}
footer{margin-top:40px;padding-top:12px;border-top:1px solid var(--line)}a{color:#1a63b8}
@media print{body{margin:0;max-width:none}h3{break-after:avoid}tr,svg{break-inside:avoid}}
";

/// Báo cáo của mọi đích, theo thứ tự đã cho.
pub fn write(store: &Store, sources: &[Source], range: &Range<Millis>, now: Millis) -> Result<String> {
    let period = report::title(range);
    let name = match sources {
        [only] => format!("Báo cáo {}", only.row.name()),
        _ => format!("Báo cáo {} đích", sources.len()),
    };
    let mut page = String::new();
    write!(page, "<!doctype html>\n<html lang=\"vi\">\n<meta charset=\"utf-8\">\n")?;
    write!(
        page,
        "<meta name=\"viewport\" content=\"width=device-width,initial-scale=1\">\n<title>{}, {}</title>\n",
        escape(&name),
        escape(&period)
    )?;
    writeln!(page, "<style>{STYLE}</style>\n<h1>{}</h1>\n<p>{}</p>", escape(&name), escape(&period))?;
    if range.end - now >= MINUTE {
        writeln!(page, "<p class=\"muted\">Số đo tới {}</p>", format::exact(now))?;
    }
    for source in sources {
        section(&mut page, store, source, range, now, sources.len() > 1)?;
    }
    let link = AUTHOR_PAGE.trim_start_matches("https://");
    let made = format::exact(now);
    write!(page, "<footer>Lập bằng {NAME} lúc {made}. Tác giả: <a href=\"{AUTHOR_PAGE}\">{link}</a></footer>\n</html>\n")?;
    Ok(page)
}

fn section(page: &mut String, store: &Store, source: &Source, range: &Range<Millis>, now: Millis, is_one_of_many: bool) -> Result<()> {
    let addr = source.row.addr.to_string();
    if is_one_of_many {
        writeln!(page, "<h2>{}</h2>", escape(&source.row.name()))?;
    }
    if addr != source.row.name() {
        writeln!(page, "<p class=\"muted\">Địa chỉ {addr}</p>")?;
    }
    let route = report::route_at(&source.routes, range.end - 1);
    let reading = read(store, source, range, route)?;
    let series = &reading.span.series;
    let total = Bucket::total(&series.destination);
    let stats = reading.span.stats();
    writeln!(page, "<p class=\"verdict\">{}</p>", escape(&verdict(source, &total, route.map(|row| &row.route), &stats)))?;
    if total.sent == 0 {
        return Ok(());
    }
    summary(page, &total)?;

    let changes: Vec<&[RouteRow]> = source.routes.windows(2).filter(|pair| !pair[1].baseline && range.contains(&pair[1].first)).collect();
    let marks: Vec<Millis> = if source.shows_changes { changes.iter().map(|pair| pair[1].first).collect() } else { Vec::new() };
    for graph in &source.graphs {
        let (name, buckets) = match graph {
            None => ("tới đích".into(), Some(&series.destination)),
            Some(hop) => (format!("tới hop {}", hop + 1), series.hops.get(*hop)),
        };
        if let Some(buckets) = buckets {
            writeln!(page, "<h3>Độ trễ {name}</h3>")?;
            chart(page, buckets, range, &marks)?;
        }
    }
    let detour = if marks.is_empty() { "" } else { " Vạch đứt màu cam là lúc đổi đường." };
    writeln!(
        page,
        "<p class=\"muted\">Xanh đậm là trung bình, xanh nhạt lên tới mức cao nhất. Vạch đỏ ở dưới là mất gói.{detour} Chỗ trống không có vạch đỏ là lúc không đo.</p>"
    )?;
    if let Some(row) = route {
        hops(page, source, &row.route, &stats, total.sent)?;
        let from = row.first.max(range.start);
        if from > range.start {
            writeln!(page, "<p class=\"muted\">Bảng này tính từ {}, lúc đường đang dùng bắt đầu.</p>", format::clock(from, true))?;
        }
    }
    if source.shows_changes {
        route_changes(page, &changes)?;
    }
    incidents(page, &reading, range, now)
}

/// Số liệu từng hop chỉ tính trên đường dùng sau cùng, vì hop cùng số thứ tự ở đường khác là một router khác.
fn read(store: &Store, source: &Source, range: &Range<Millis>, route: Option<&RouteRow>) -> Result<Reading> {
    let length = range.end - range.start;
    let window = |buckets: Millis| Window {
        target: source.row.id,
        from: range.start,
        to: range.end,
        buckets: buckets.clamp(1, MOST_BARS as Millis) as usize,
        stats_from: route.map_or(range.start, |row| row.first.max(range.start)),
    };
    // Mỗi cột chứa ít nhất một lần đo, kể cả khi nhịp đo hơi xô lệch, nên giữa các cột không có khe hở giả.
    let reading = history::read_all(store, window(length / (2 * Millis::from(source.row.interval_ms).max(1))))?;
    let step = length / reading.span.series.destination.len() as Millis;
    if reading.span.coarsest > step { history::read_all(store, window(length / reading.span.coarsest)) } else { Ok(reading) }
}

/// Kết luận ngắn: có mất gói đáng kể không, và nên kiểm tra từ hop nào.
fn verdict(source: &Source, total: &Bucket, route: Option<&Route>, stats: &[HopStats]) -> String {
    let limit = source.rules.loss.value;
    let loss = total.lost as f32 / total.sent.max(1) as f32;
    if total.sent == 0 {
        return "Không có số đo trong khoảng này.".into();
    }
    if total.lost == total.sent {
        return "Đích không trả lời ping lần nào trong khoảng này.".into();
    }
    if total.lost == 0 {
        return "Không mất gói nào tới đích.".into();
    }
    let told = format!("Mất {} số gói tới đích", format::percent(loss));
    let is_heavy = |loss: f32| loss * 100.0 >= limit as f32;
    if !is_heavy(loss) {
        return format!("{told}, dưới mức {limit}%.");
    }
    let told = format!("{told}, chạm mức {limit}%.");
    let Some(route) = route.filter(|route| route.reached) else { return told };
    let carried = carried_loss(&stats[..stats.len().min(route.hops.len())]);
    // Hop im lặng không cho biết gì, nên bắt đầu từ hop đầu tiên có trả lời.
    let start = carried.iter().zip(stats).position(|(carried, own)| is_heavy(*carried) && own.avg_us.is_some());
    match start {
        Some(hop) if hop + 1 < route.hops.len() => {
            format!("{told} Mất gói kéo dài liên tục từ hop {} tới đích, nên kiểm tra từ hop này.", hop + 1)
        }
        Some(_) => format!("{told} Các hop phía trước không mất nhiều như vậy, nên kiểm tra ở đích hoặc đoạn cuối."),
        None => told,
    }
}

fn summary(page: &mut String, total: &Bucket) -> Result<()> {
    let latency = |us: u32| if total.lost == total.sent { "–".into() } else { format!("{} ms", format::ms(us)) };
    let cells = [
        ("Số gói đã gửi", format::count(total.sent)),
        ("Mất gói", format::percent(total.lost as f32 / total.sent as f32)),
        ("Trung bình", latency(total.avg_us().unwrap_or(0))),
        ("Thấp nhất", latency(total.min_us)),
        ("Cao nhất", latency(total.max_us)),
    ];
    table(page, &cells.each_ref().map(|(name, _)| (*name, true)), [cells.map(|(_, value)| escape(&value))])
}

fn chart(page: &mut String, buckets: &[Bucket], range: &Range<Millis>, changes: &[Millis]) -> Result<()> {
    const LEFT: f64 = 56.0;
    const RIGHT: f64 = 1060.0;
    const TOP: f64 = 10.0;
    const FLOOR: f64 = 210.0;
    /// Dải mất gói nằm dưới đồ thị.
    const LOSS: f64 = 24.0;
    let highest = buckets.iter().filter(|bucket| bucket.avg_us().is_some()).map(|bucket| bucket.max_us).max().unwrap_or(0);
    let scale = Scale::covering(highest as f32 / 1000.0);
    let y = |ms: f64| FLOOR - ms / f64::from(scale.top) * (FLOOR - TOP);
    let length = (range.end - range.start) as f64;
    let x = |at: Millis| LEFT + (at - range.start) as f64 / length * (RIGHT - LEFT);
    writeln!(page, "<svg viewBox=\"0 0 1060 260\" role=\"img\" aria-label=\"Đồ thị độ trễ và mất gói\">")?;
    for (value, text) in scale.ticks() {
        let y = y(f64::from(value));
        let unit = if value >= scale.top - scale.step / 2.0 { " ms" } else { "" };
        write!(page, "<line class=\"grid\" x1=\"{LEFT}\" x2=\"{RIGHT}\" y1=\"{y:.1}\" y2=\"{y:.1}\"/>")?;
        writeln!(page, "<text x=\"{}\" y=\"{:.1}\" text-anchor=\"end\">{text}{unit}</text>", LEFT - 6.0, y + 4.0)?;
    }
    for (at, text) in format::time_ticks(range.start, range.end, 10) {
        writeln!(page, "<text x=\"{:.1}\" y=\"{}\" text-anchor=\"middle\">{text}</text>", x(at).min(RIGHT - 18.0), FLOOR + LOSS + 18.0)?;
    }
    let width = (RIGHT - LEFT) / buckets.len() as f64;
    // Cột này lấn sang cột sau một chút. Vừa khít thì trình duyệt làm tròn, có chỗ hở ra một khe trông như lúc không đo.
    let wide = width + 0.05;
    for (index, bucket) in buckets.iter().enumerate().filter(|(_, bucket)| bucket.sent > 0) {
        let left = LEFT + index as f64 * width;
        let bar = |class: &str, top: f64, bottom: f64| {
            format!(
                "<rect class=\"{class}\" x=\"{left:.2}\" y=\"{top:.1}\" width=\"{wide:.2}\" height=\"{:.1}\"/>",
                (bottom - top).max(1.0)
            )
        };
        let loss = bucket.lost as f32 / bucket.sent as f32;
        let mut told = format::clock(range.start + (index as f64 / buckets.len() as f64 * length) as Millis, true);
        write!(page, "<g>")?;
        if let Some(average) = bucket.avg_us() {
            let [least, average, most] = [bucket.min_us, average, bucket.max_us].map(|us| y(f64::from(us) / 1000.0));
            write!(page, "{}{}", bar("span", most, least), bar("avg", average, FLOOR))?;
            write!(told, ": {} ms", format::ms(bucket.avg_us().unwrap_or(0)))?;
            if bucket.min_us != bucket.max_us {
                write!(told, " ({} tới {})", format::ms(bucket.min_us), format::ms(bucket.max_us))?;
            }
        }
        if bucket.lost > 0 {
            write!(page, "{}", bar("lost", FLOOR + LOSS - (LOSS - 4.0) * f64::from(loss.max(0.15)), FLOOR + LOSS))?;
            write!(told, ", mất gói {}", format::percent(loss))?;
        }
        writeln!(page, "{}<title>{told}</title></g>", bar("hit", TOP, FLOOR + LOSS))?;
    }
    for at in changes {
        let (x, told) = (x(*at), format::clock(*at, true));
        writeln!(
            page,
            "<line class=\"change\" x1=\"{x:.1}\" x2=\"{x:.1}\" y1=\"{TOP}\" y2=\"{}\"><title>{told}: đổi đường</title></line>",
            FLOOR + LOSS
        )?;
    }
    writeln!(page, "</svg>")?;
    Ok(())
}

fn hops(page: &mut String, source: &Source, route: &Route, stats: &[HopStats], sent: u32) -> Result<()> {
    writeln!(page, "<h3>Đường đi</h3>")?;
    let carried = carried_loss(&stats[..stats.len().min(route.hops.len())]);
    let row = |name: String, addr: Option<IpAddr>, stats: &HopStats, carried: f32| {
        let host = addr.and_then(|addr| source.names.get(&addr)?.clone()).unwrap_or_default();
        let loss = format::percent(stats.loss());
        let loss = match stats.avg_us {
            None => format!("<span class=\"muted\">{loss}</span>"),
            Some(_) if carried > 0.0 => format!("<span class=\"bad\">{loss}</span>"),
            Some(_) if stats.lost > 0 => format!("<span class=\"muted\">{loss}, riêng router này</span>"),
            Some(_) => loss,
        };
        let [average, least, most, jitter] = [stats.avg_us, stats.min_us, stats.max_us, stats.jitter_us].map(format::ms_or_dash);
        [name, addr.map_or("không trả lời".into(), |addr| addr.to_string()), escape(&host), loss, average, least, most, jitter]
    };
    let nothing = HopStats::default();
    let mut rows: Vec<_> = (0..route.hops.len())
        .map(|hop| {
            let name = if route.reached && hop + 1 == route.hops.len() { "Đích".into() } else { (hop + 1).to_string() };
            row(name, route.addr(hop), stats.get(hop).unwrap_or(&nothing), carried.get(hop).copied().unwrap_or(0.0))
        })
        .collect();
    if !route.reached {
        rows.push(row("Đích".into(), Some(source.row.addr), &HopStats { sent, lost: sent, ..nothing }, 0.0));
    }
    let head = [
        ("Hop", false),
        ("Địa chỉ", false),
        ("Tên máy", false),
        ("Mất gói", true),
        ("Trung bình (ms)", true),
        ("Thấp nhất", true),
        ("Cao nhất", true),
        ("Jitter", true),
    ];
    table(page, &head, rows)
}

fn route_changes(page: &mut String, changes: &[&[RouteRow]]) -> Result<()> {
    if changes.is_empty() {
        writeln!(page, "<h3>Không đổi đường lần nào</h3>")?;
        return Ok(());
    }
    writeln!(page, "<h3>Đổi đường {} lần</h3>", changes.len())?;
    let mut rows = Vec::new();
    for pair in changes {
        let (old, new) = (&pair[0].route, &pair[1].route);
        let told = |route: &Route, hop: Option<usize>| {
            hop.map_or("không có".into(), |hop| {
                route.addr(hop).map_or("không trả lời".into(), |addr| format!("{addr} (hop {})", hop + 1))
            })
        };
        let mut time = format::clock(pair[1].first, true);
        for row in align(old, new).iter().filter(|row| matches!(row.kind, RowKind::Changed | RowKind::Added | RowKind::Removed)) {
            // Các hop đổi cùng một lúc chỉ ghi giờ một lần.
            rows.push([std::mem::take(&mut time), told(old, row.old), told(new, row.new)]);
        }
    }
    table(page, &[("Lúc", false), ("Đường cũ", false), ("Đường mới", false)], rows)
}

/// Mất kết nối và các cảnh báo khác.
fn incidents(page: &mut String, reading: &Reading, range: &Range<Millis>, now: Millis) -> Result<()> {
    let outages = report::outages(&reading.events, range, now);
    if outages.is_empty() {
        writeln!(page, "<h3>Không mất kết nối lần nào</h3>")?;
    } else {
        let total = format::exact_duration(report::total(&outages));
        writeln!(page, "<h3>Mất kết nối {} lần, tổng cộng {total}</h3>", outages.len())?;
    }
    let rows: Vec<_> = reading
        .events
        .iter()
        .filter(|event| event.topic != Topic::Route)
        .map(|event| {
            [format::clock(event.first, true), escape(&capitalized(&event.words(None))), escape(&event.length(now).unwrap_or_default())]
        })
        .collect();
    if rows.is_empty() {
        return Ok(());
    }
    table(page, &[("Bắt đầu", false), ("Sự việc", false), ("Kéo dài", false)], rows)
}

/// Mỗi cột có tên, và có phải là cột số hay không. Nội dung các ô là HTML sẵn.
fn table<const N: usize>(page: &mut String, head: &[(&str, bool); N], rows: impl IntoIterator<Item = [String; N]>) -> Result<()> {
    let class = |index: usize| if head[index].1 { " class=\"n\"" } else { "" };
    write!(page, "<div class=\"wide\"><table>\n<tr>")?;
    for (index, (name, _)) in head.iter().enumerate() {
        write!(page, "<th{}>{name}</th>", class(index))?;
    }
    writeln!(page, "</tr>")?;
    for row in rows {
        write!(page, "<tr>")?;
        for (index, cell) in row.iter().enumerate() {
            write!(page, "<td{}>{cell}</td>", class(index))?;
        }
        writeln!(page, "</tr>")?;
    }
    writeln!(page, "</table></div>")?;
    Ok(())
}

/// Tên máy lấy từ DNS, ai cũng đặt được, nên không được để nó thành mã HTML.
fn escape(text: &(impl Display + ?Sized)) -> String {
    text.to_string().replace('&', "&amp;").replace('<', "&lt;").replace('>', "&gt;").replace('"', "&quot;")
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::format::HOUR;
    use crate::report::testing::{START, measured};
    use crate::route::testing::{DEST, ip};

    #[test]
    fn report_tells_where_packets_are_lost() {
        let (_dir, store, mut source) = measured();
        source.names.insert(ip(2), Some("<script>alert(1)</script>".into()));
        let page = write(&store, &[source], &(START..START + 2 * MINUTE), START + 2 * MINUTE).unwrap();
        let has = |text: &str| assert!(page.contains(text), "thiếu “{text}”:\n{page}");
        has("Báo cáo a.vn");
        has("Mất 50% số gói tới đích, chạm mức 10%. Mất gói kéo dài liên tục từ hop 2 tới đích, nên kiểm tra từ hop này.");
        has("<td>Đích</td><td>9.9.9.9</td>");
        has("Độ trễ tới đích");
        has("&lt;script&gt;");
        has("https://github.com/lploi91");
        assert!(!page.contains("<script"), "tên máy trong DNS không được chạy thành mã");
        assert!(!page.contains("src="), "không lấy gì từ mạng");
        assert_eq!(page.matches("class=\"hit\"").count(), 6, "20 giây một cột, không có cột trống");
    }

    #[test]
    fn route_change_is_listed_unless_hidden() {
        let (_dir, store, mut source) = measured();
        let now = START + 4 * MINUTE;
        let range = START..START + HOUR;
        let page = write(&store, std::slice::from_ref(&source), &range, now).unwrap();
        assert!(page.contains("Đổi đường 1 lần") && page.contains("<td>10.0.0.2 (hop 2)</td><td>10.0.0.7 (hop 2)</td>"));
        assert!(page.contains("class=\"change\"") && page.contains("Bảng này tính từ") && page.contains("Số đo tới"));
        source.shows_changes = false;
        let page = write(&store, &[source], &range, now).unwrap();
        assert!(!page.contains("Đổi đường 1 lần") && !page.contains("class=\"change\""));
    }

    #[test]
    fn verdict_does_not_blame_a_lazy_router() {
        let (_dir, _store, source) = measured();
        let stats = |lost| HopStats { sent: 100, lost, avg_us: Some(10), ..HopStats::default() };
        let total = |lost| Bucket { sent: 100, lost, sum_us: 1000, ..Bucket::default() };
        let route = crate::route::testing::route("1 2 * D");
        let silent = HopStats { sent: 100, lost: 100, ..HopStats::default() };
        let told = |lost, hops: [HopStats; 4]| verdict(&source, &total(lost), Some(&route), &hops);
        assert_eq!(told(0, [stats(0), stats(60), silent, stats(0)]), "Không mất gói nào tới đích.");
        assert_eq!(told(3, [stats(0), stats(60), silent, stats(3)]), "Mất 3% số gói tới đích, dưới mức 10%.");
        assert!(told(30, [stats(0), stats(0), silent, stats(30)]).ends_with("kiểm tra ở đích hoặc đoạn cuối."));
        assert!(told(30, [stats(0), stats(35), silent, stats(30)]).contains("từ hop 2 tới đích"));
        assert_eq!(told(100, [stats(0), stats(0), silent, silent]), "Đích không trả lời ping lần nào trong khoảng này.");
        assert_eq!(source.row.addr, DEST);
    }

    #[test]
    fn nothing_measured_is_said_plainly() {
        let (_dir, store, source) = measured();
        let page = write(&store, &[source], &(START - 2 * HOUR..START - HOUR), START).unwrap();
        assert!(page.contains("Không có số đo trong khoảng này.") && !page.contains("<svg"));
    }
}
