//! Hộp thoại xuất báo cáo: chọn khoảng thời gian, xem trước, rồi lưu thành hình PNG, trang HTML hoặc bảng số CSV.

use super::graph::Subject;
use super::period::{self, Draft};
use super::picture;
use super::sheet::{MOST_BUCKETS, Sheet, Wanted};
use super::targets;
use super::theme::{bold, palette};
use crate::history::{History, Reading};
use crate::lang::{Lang, lang, with_lang};
use crate::model::Millis;
use crate::monitor::{KEEP_MINUTES, State};
use crate::report::{self, Source, Unit, file, page, table};
use crate::store::Store;
use crate::{tr, trf};
use egui::{
    Align, Button, Color32, ColorImage, Context, Direction, Id, Image, Label, Layout, Modal, Popup, PopupCloseBehavior, RichText, Role,
    ScrollArea, Sense, Stroke, StrokeKind, TextureHandle, TextureOptions, Ui, UiBuilder, Vec2, WidgetInfo, vec2,
};
use std::collections::BTreeMap;
use std::fs::File;
use std::io::Write as _;
use std::ops::Range;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::sync::mpsc::{Receiver, TryRecvError, channel};

/// Nơi lưu hình.
pub struct Studio {
    pub folder: PathBuf,
}

/// Người dùng muốn xuất những đồ thị này, trước hết là của khoảng đang xem.
pub struct Request {
    pub graphs: Vec<Wanted>,
    pub range: Range<Millis>,
}

pub struct Export {
    graphs: Vec<Wanted>,
    /// `None` là khoảng tự chọn.
    unit: Option<Unit>,
    range: Range<Millis>,
    /// Tiếng của báo cáo, có thể khác với tiếng của cửa sổ, để gửi cho người đọc tiếng khác.
    lang: Lang,
    draft: Draft,
    stage: Stage,
    /// Nội dung của hình bằng lời, cho người dùng trình đọc màn hình.
    about: String,
    /// Hình dựng xong gần nhất. Đang dựng hình khác thì nó vẫn hiện mờ, để cửa sổ không nháy.
    picture: Option<Picture>,
    saving: Option<Receiver<Result<Vec<PathBuf>, String>>>,
    saved: Option<Result<Vec<PathBuf>, String>>,
}

#[derive(Clone, Copy)]
enum Kind {
    Page,
    Table,
}

enum Stage {
    Reading,
    Drawing { name: String, result: Receiver<Result<ColorImage, String>> },
    Done,
    Failed(String),
}

struct Picture {
    /// Tên tệp, chưa có đuôi.
    name: String,
    image: Arc<ColorImage>,
    preview: TextureHandle,
}

impl Export {
    pub fn open(request: Request) -> Self {
        let Request { graphs, range } = request;
        Self {
            graphs,
            unit: None,
            lang: lang(),
            draft: Draft::of(&range),
            range,
            stage: Stage::Reading,
            about: String::new(),
            picture: None,
            saving: None,
            saved: None,
        }
    }

    fn choose(&mut self, unit: Option<Unit>, range: Range<Millis>) {
        self.unit = unit;
        if range != self.range {
            (self.range, self.stage, self.saved) = (range, Stage::Reading, None);
        }
    }

    /// Trả về `false` khi người dùng đóng hộp thoại.
    pub fn show(&mut self, ui: &Ui, studio: &Studio, history: &mut History, state: &State, now: Millis) -> bool {
        self.advance(ui.ctx(), history, state);
        let screen = ui.ctx().content_rect().size();
        let mut closed = false;
        let modal = Modal::new(Id::unique("xuất hình")).show(ui.ctx(), |ui| {
            ui.set_width((screen.x - 100.0).min(1040.0));
            ui.horizontal(|ui| {
                ui.label(RichText::new(tr!("Chọn khoảng để xuất", "Choose the period to export")).font(bold(18.0)));
                ui.with_layout(Layout::right_to_left(Align::Center), |ui| self.languages(ui));
            });
            ui.add_space(4.0);
            ui.horizontal(|ui| self.periods(ui, now));
            ui.add_space(4.0);
            self.preview(ui, (screen.y - 230.0).max(160.0));
            ui.add_space(4.0);
            let buttons = |ui: &mut Ui| {
                closed = ui.button(tr!("Đóng", "Close")).clicked();
                let ready = matches!(self.stage, Stage::Done) && self.saving.is_none();
                if ui.add_enabled(ready, Button::new(tr!("Lưu hình", "Save image"))).clicked() {
                    self.save(ui.ctx(), studio);
                }
                let sources = self.sources(state);
                for (kind, name, hint) in [
                    (
                        Kind::Page,
                        tr!("Lưu HTML", "Save HTML"),
                        tr!(
                            "Trang báo cáo mở bằng trình duyệt: kết luận, đồ thị, bảng hop, đổi đường và sự cố",
                            "A report page for the web browser: verdict, graphs, hop table, route changes and incidents"
                        ),
                    ),
                    (
                        Kind::Table,
                        tr!("Lưu CSV", "Save CSV"),
                        tr!("Từng số đo, mở bằng Excel. Mỗi đích một tệp", "Every measurement, for Excel. One file per target"),
                    ),
                ] {
                    let button = ui.add_enabled(!sources.is_empty() && self.saving.is_none(), Button::new(name));
                    if button.on_hover_text(hint).clicked() {
                        self.save_data(ui.ctx(), studio, history.path(), kind, sources.clone(), now);
                    }
                }
                ui.with_layout(Layout::left_to_right(Align::Center), |ui| self.outcome(ui, studio));
            };
            ui.horizontal(|ui| ui.with_layout(Layout::right_to_left(Align::Center), buttons));
        });
        !(closed || modal.should_close())
    }

    fn languages(&mut self, ui: &mut Ui) {
        let mut chosen = self.lang;
        // Xếp từ phải sang, nên tiếng cuối cùng đứng trước.
        for lang in Lang::ALL.into_iter().rev() {
            let button = ui.selectable_value(&mut chosen, lang, lang.name());
            button.widget_info(|| {
                WidgetInfo::selected(Role::RadioButton, true, self.lang == lang, trf!("Báo cáo bằng {}", "Report in {}", lang.name()))
            });
        }
        ui.label(tr!("Tiếng của báo cáo", "Report language"));
        if chosen != self.lang {
            (self.lang, self.stage, self.saved) = (chosen, Stage::Reading, None);
        }
    }

    fn periods(&mut self, ui: &mut Ui, now: Millis) {
        for unit in Unit::ALL {
            if ui.selectable_label(self.unit == Some(unit), unit.name()).clicked() {
                // Khoảng đang xem thường kéo tới hiện tại, nên lấy giờ, ngày hay tháng ở cuối khoảng.
                self.choose(Some(unit), unit.around((self.range.end - 1).min(now)));
            }
        }
        let own = ui.selectable_label(self.unit.is_none(), tr!("Tuỳ chọn", "Custom"));
        if own.clicked() {
            self.draft = Draft::of(&self.range);
        }
        Popup::from_toggle_button_response(&own).close_behavior(PopupCloseBehavior::CloseOnClickOutside).show(|ui| {
            ui.set_max_width(270.0);
            if let Some(range) = self.draft.show(ui, tr!("Dùng khoảng này", "Use this period"), now) {
                self.choose(None, range);
                ui.close();
            }
        });
        ui.add_space(8.0);
        let neighbours = neighbours(self.unit, &self.range, now);
        for (sign, name, range) in
            [("‹", tr!("Khoảng liền trước", "Previous period"), neighbours.0), ("›", tr!("Khoảng liền sau", "Next period"), neighbours.1)]
        {
            let button = ui.add_enabled(range.is_some(), Button::new(sign));
            button.widget_info(|| WidgetInfo::labeled(Role::Button, range.is_some(), name));
            if button.on_hover_text(name).clicked()
                && let Some(range) = range
            {
                self.choose(self.unit, range);
            }
        }
        ui.label(RichText::new(report::title(&self.range)).strong());
    }

    fn preview(&self, ui: &mut Ui, height: f32) {
        let palette = palette(ui);
        let (area, response) = ui.allocate_exact_size(vec2(ui.available_width(), height), Sense::hover());
        response.widget_info(|| WidgetInfo::labeled(Role::Image, true, &self.about));
        ui.painter().rect(area, 4.0, palette.side, Stroke::new(1.0, palette.line), StrokeKind::Outside);
        if let Some(picture) = &self.picture {
            let fresh = matches!(self.stage, Stage::Done);
            let mut inside = ui.new_child(UiBuilder::new().max_rect(area));
            ScrollArea::vertical().auto_shrink(false).max_height(height).show(&mut inside, |ui| {
                let size = picture.preview.resolution_vec2();
                let width = ui.available_width();
                let tint = if fresh { Color32::WHITE } else { Color32::from_white_alpha(90) };
                ui.add(Image::from_texture((picture.preview.id(), Vec2::new(width, width * size.y / size.x))).tint(tint));
            });
        }
        let message = match &self.stage {
            Stage::Done => return,
            Stage::Reading => tr!("Đang đọc số đo…", "Reading the measurements…"),
            Stage::Drawing { .. } => tr!("Đang dựng hình…", "Drawing the image…"),
            Stage::Failed(reason) => reason,
        };
        // Vẽ chồng lên khung chứ không xếp tiếp vào cột, để các phần bên dưới không nhích đi.
        let inside = UiBuilder::new().max_rect(area.shrink(16.0));
        if let Stage::Failed(_) = self.stage {
            targets::problem(&mut ui.new_child(inside), message);
        } else {
            ui.new_child(inside.layout(Layout::centered_and_justified(Direction::TopDown))).label(message);
        }
    }

    /// Lưu ở đâu, hoặc đã lưu thành tệp nào.
    fn outcome(&mut self, ui: &mut Ui, studio: &Studio) {
        if self.saving.is_some() {
            ui.label(RichText::new(tr!("Đang lưu…", "Saving…")).weak());
            return;
        }
        match &self.saved {
            None => _ = ui.label(RichText::new(trf!("Lưu vào {}", "Saves to {}", studio.folder.display())).weak()),
            Some(Err(problem)) => targets::problem(ui, problem),
            Some(Ok(paths)) => {
                let Some(path) = paths.first() else { return };
                let name = match &paths[..] {
                    [only] => only.file_name().unwrap_or_default().to_string_lossy().into_owned(),
                    many => trf!("{} tệp", "{} files", many.len()),
                };
                let full: Vec<_> = paths.iter().map(|path| path.display().to_string()).collect();
                // Tên dài thì cắt bớt, nút đứng sau vẫn phải nằm trong cửa sổ.
                let room = (ui.available_width() - 110.0).max(60.0);
                ui.scope(|ui| {
                    ui.set_max_width(room);
                    ui.add(Label::new(trf!("Đã lưu {name}", "Saved {name}")).truncate()).on_hover_text(full.join("\n"));
                });
                if ui.button(tr!("Mở thư mục", "Open folder")).clicked()
                    && let Err(error) = picture::reveal(path)
                {
                    self.saved = Some(Err(trf!(
                        "Đã lưu {}, nhưng không mở được thư mục: {error}",
                        "Saved {}, but the folder could not be opened: {error}",
                        path.display()
                    )));
                }
            }
        }
    }

    /// Đi tiếp một bước: đọc xong số đo thì nhờ dựng, dựng xong thì đưa lên cửa sổ.
    fn advance(&mut self, ctx: &Context, history: &mut History, state: &State) {
        if let Some(saved) =
            self.saving.as_ref().and_then(|result| settled(result, tr!("Không lưu được tệp.", "The file could not be saved.")))
        {
            (self.saved, self.saving) = (Some(saved), None);
        }
        match &self.stage {
            Stage::Reading => {
                if let Some(read) = self.read(history) {
                    self.stage = read.map_or_else(Stage::Failed, |readings| {
                        let read = |id| readings.get(&id).copied();
                        let sheet = with_lang(self.lang, || Sheet::new(state, &self.graphs, &self.range, read));
                        self.about = trf!("Xem trước: {}", "Preview: {}", with_lang(self.lang, || sheet.about()));
                        start_drawing(ctx, sheet, self.lang)
                    });
                }
            }
            Stage::Drawing { name, result } => match settled(result, tr!("Không dựng được hình này.", "This image could not be drawn."))
            {
                None => {}
                Some(Err(reason)) => self.stage = Stage::Failed(reason),
                Some(Ok(image)) => {
                    let preview = ctx.load_texture("hình xem trước", picture::halved(&image), TextureOptions::LINEAR);
                    self.picture = Some(Picture { name: name.clone(), image: Arc::new(image), preview });
                    self.stage = Stage::Done;
                }
            },
            Stage::Done | Stage::Failed(_) => {}
        }
    }

    /// Số đo của mọi đích có trong hình; `None` là chưa đọc xong.
    fn read<'a>(&self, history: &'a mut History) -> Option<Result<BTreeMap<i64, &'a Reading>, String>> {
        let window = |graph: &Wanted| period::split(graph.target, &self.range, MOST_BUCKETS);
        self.graphs.iter().for_each(|graph| history.ask_picture(window(graph)));
        let history = &*history;
        let read = |graph: &Wanted| match history.picture(window(graph))? {
            Ok(reading) => Some(Ok((graph.target, reading))),
            Err(error) => Some(Err(trf!("Không đọc được lịch sử: {error}", "Cannot read the history: {error}"))),
        };
        self.graphs.iter().map(read).collect()
    }

    fn save(&mut self, ctx: &Context, studio: &Studio) {
        let Some(Picture { name, image, .. }) = &self.picture else { return };
        let (name, image, folder) = (name.clone(), image.clone(), studio.folder.clone());
        self.saving = Some(in_background(ctx, move || picture::save(&image, &folder, &name).map(|path| vec![path])));
    }

    /// Mỗi đích có trong các đồ thị đang xuất, theo đúng thứ tự.
    fn sources(&self, state: &State) -> Vec<Source> {
        let mut sources: Vec<Source> = Vec::new();
        for Wanted { target, subject, shows_changes } in &self.graphs {
            let graph = match subject {
                Subject::Hop(index) => Some(*index),
                Subject::Destination => None,
            };
            if let Some(source) = sources.iter_mut().find(|source| source.row.id == *target) {
                source.shows_changes |= shows_changes;
                if !source.graphs.contains(&graph) {
                    source.graphs.push(graph);
                }
            } else if let Some(target) = state.target(*target) {
                sources.push(Source {
                    row: target.row.clone(),
                    routes: target.routes.clone(),
                    rules: target.rules,
                    names: state.names.clone(),
                    graphs: vec![graph],
                    shows_changes: *shows_changes,
                });
            }
        }
        sources
    }

    fn save_data(&mut self, ctx: &Context, studio: &Studio, history: &Path, kind: Kind, sources: Vec<Source>, now: Millis) {
        let (folder, history, range) = (studio.folder.clone(), history.to_owned(), self.range.clone());
        let lang = self.lang;
        self.saving = Some(in_background(ctx, move || {
            let store =
                Store::open(&history).map_err(|error| trf!("Không đọc được lịch sử: {error:#}", "Cannot read the history: {error:#}"))?;
            let period = with_lang(lang, || report::file_name(&range));
            match kind {
                Kind::Page => {
                    let name = match &sources[..] {
                        [only] => only.row.name(),
                        many => with_lang(lang, || trf!("Báo cáo {} đích", "Report for {} targets", many.len())),
                    };
                    let page = with_lang(lang, || page::write(&store, &sources, &range, now))
                        .map_err(|error| trf!("Không lập được báo cáo: {error:#}", "Cannot make the report: {error:#}"))?;
                    file::save(&folder, &format!("{name} {period}"), "html", |file| file.write_all(page.as_bytes())).map(|path| vec![path])
                }
                Kind::Table => {
                    let save = |source: &Source| {
                        let write = |file: &mut File| table::write(&store, source, &range, file);
                        file::save(&folder, &format!("{} {period}", source.row.name()), "csv", write)
                    };
                    sources.iter().map(save).collect()
                }
            }
        }));
    }
}

/// Khoảng liền trước và liền sau, nếu có thể có số đo.
fn neighbours(unit: Option<Unit>, range: &Range<Millis>, now: Millis) -> (Option<Range<Millis>>, Option<Range<Millis>>) {
    let length = range.end - range.start;
    let (earlier, later, least) = match unit {
        Some(unit) => (unit.step(range, false), unit.step(range, true), 0),
        // Khoảng đang xem vừa chạm tới hiện tại, nên khoảng sau nó gần như chưa có gì.
        None => (range.start - length..range.start, range.end..range.end + length, length / 20),
    };
    ((earlier.end > now - KEEP_MINUTES).then_some(earlier), (later.start + least < now).then_some(later))
}

fn start_drawing(ctx: &Context, sheet: Sheet, lang: Lang) -> Stage {
    if sheet.is_empty() {
        return Stage::Failed(
            tr!("Các đích trong hình này đã bị xoá khỏi danh sách.", "The targets in this image have been removed from the list.").into(),
        );
    }
    let name = with_lang(lang, || sheet.file_name());
    Stage::Drawing { name, result: in_background(ctx, move || Ok(with_lang(lang, || picture::draw(&sheet)))) }
}

/// Làm ở luồng khác, xong thì đánh thức cửa sổ.
fn in_background<T: Send + 'static>(ctx: &Context, work: impl FnOnce() -> T + Send + 'static) -> Receiver<T> {
    let (reply, result) = channel();
    let (ctx, lang) = (ctx.clone(), lang());
    std::thread::spawn(move || {
        let _ = reply.send(with_lang(lang, work));
        ctx.request_repaint();
    });
    result
}

/// Kết quả của việc làm ở luồng khác, nếu đã có. Luồng đó sập thì coi như hỏng vì `lost`.
fn settled<T>(result: &Receiver<Result<T, String>>, lost: &str) -> Option<Result<T, String>> {
    match result.try_recv() {
        Ok(result) => Some(result),
        Err(TryRecvError::Empty) => None,
        Err(TryRecvError::Disconnected) => Some(Err(lost.into())),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::format::HOUR;

    #[test]
    fn arrows_stay_where_there_are_measurements() {
        let now = 1_700_000_000_000;
        let own = |end: Millis| neighbours(None, &(end - HOUR..end), now);
        assert_eq!(own(now - 10 * HOUR), (Some(now - 12 * HOUR..now - 11 * HOUR), Some(now - 10 * HOUR..now - 9 * HOUR)));
        assert_eq!(own(now - HOUR / 21).1, None, "khoảng sau gần như chưa có gì");
        assert!(own(now - HOUR / 19).1.is_some());
        assert_eq!(own(now - KEEP_MINUTES + HOUR).0, None, "số đo cũ hơn đã bị dọn");
        let month = Unit::Month.around(now);
        assert_eq!(neighbours(Some(Unit::Month), &month, now), (Some(Unit::Month.around(month.start - 1)), None));
        assert_eq!(neighbours(Some(Unit::Month), &month, month.end + 1).1, Some(Unit::Month.around(month.end)));
    }
}
