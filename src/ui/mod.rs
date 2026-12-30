//! Giao diện.

mod alerts;
mod board;
mod card;
pub mod compare;
mod connect;
mod draw;
pub mod export;
mod grade;
mod graph;
pub mod hops;
mod outlets;
mod overview;
pub mod period;
pub mod picture;
pub mod raster;
mod sheet;
mod target;
pub mod targets;
pub mod theme;
pub mod timeline;
pub mod view;

use crate::AUTHOR_PAGE;
use crate::history::History;
use crate::lang::{Lang, lang, set_lang};
use crate::model::{Millis, now_ms};
use crate::monitor::{Monitor, State};
use crate::net::resolve::Family;
use crate::{tr, trf};
use alerts::Alerts;
use board::{Act, Board};
use egui::{CentralPanel, Frame, Painter, Panel, Rect, RichText, Shape, Stroke, Ui, pos2, vec2};
use export::{Export, Studio};
use overview::Overview;
use std::path::Path;
use target::View;
use targets::Draft;
use theme::Palette;

/// Trang nào đang mở.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Place {
    /// Trang của đích trong [`App::selected`].
    Target,
    Overview,
    Board,
    Alerts,
}

/// Chỗ cần mở ở trang của một đích, khi người dùng bấm vào một sự việc ở trang khác.
#[derive(Clone, Copy, Debug)]
enum Jump {
    /// Lần đổi sang đường có mã này.
    Change(i64),
    Moment {
        target: i64,
        at: Millis,
    },
}

impl Place {
    const SETTING: &str = "trang";

    fn name(self) -> &'static str {
        match self {
            Self::Target => "đích",
            Self::Overview => overview::SETTING,
            Self::Board => board::SETTING,
            Self::Alerts => alerts::SETTING,
        }
    }
}

pub struct App {
    monitor: Monitor,
    history: History,
    /// Ô nhập đích mới.
    draft: Draft,
    place: Place,
    /// Đích đang mở, hoặc mở gần nhất trước khi sang trang khác.
    selected: Option<i64>,
    /// Mã đích lớn nhất đã thấy, để nhận ra đích vừa thêm và mở nó ngay.
    newest: Option<i64>,
    view: View,
    overview: Overview,
    board: Board,
    alerts: Alerts,
    studio: Studio,
    /// Hộp thoại xuất hình, khi đang mở.
    export: Option<Export>,
}

impl App {
    pub fn new(monitor: Monitor, history: History, studio: Studio) -> Self {
        let state = monitor.state();
        let overview = Overview::open(state.settings.get(overview::SETTING));
        let board = Board::open(state.settings.get(board::SETTING));
        // Trang tổng quan và trang so sánh hay được để mở trên màn hình cả ngày, nên mở lại thì về đúng trang đó.
        let place = [Place::Target, Place::Overview, Place::Board, Place::Alerts]
            .into_iter()
            .find(|place| state.settings.get(Place::SETTING).is_some_and(|name| name == place.name()));
        drop(state);
        let place = place.unwrap_or(Place::Target);
        Self {
            monitor,
            history,
            draft: Draft::default(),
            place,
            selected: None,
            newest: None,
            view: View::default(),
            overview,
            board,
            alerts: Alerts::default(),
            studio,
            export: None,
        }
    }

    pub fn show(&mut self, ui: &mut Ui) {
        let now = now_ms();
        let Self { monitor, history, draft, place, selected, newest, view, overview, board, alerts, studio, export } = self;
        let state = monitor.state();
        let before = (*place, *selected);
        if choose(&state, selected, newest) {
            *place = Place::Target;
        }

        let is_wall = *place == Place::Overview && overview.is_wall() && !state.targets.is_empty();
        let side = Panel::left("đích").frame(Frame::new().fill(theme::palette(ui).side).inner_margin(12));
        let contents = |ui: &mut Ui| {
            footer(ui, history.path());
            ui.scope(|ui| {
                ui.spacing_mut().item_spacing.y = 2.0;
                if targets::entry(ui, tr!("Tổng quan", "Overview"), *place == Place::Overview, 0, overview::tiles) {
                    *place = Place::Overview;
                }
                if targets::entry(ui, tr!("So sánh đồ thị", "Compare graphs"), *place == Place::Board, 0, stacked_graphs) {
                    *place = Place::Board;
                }
                if targets::entry(ui, tr!("Cảnh báo", "Alerts"), *place == Place::Alerts, state.troubles(), alerts::bell) {
                    *place = Place::Alerts;
                }
            });
            ui.add_space(6.0);
            let open = selected.filter(|_| *place == Place::Target);
            if let Some(id) = targets::show(ui, &state, monitor, draft, open, now) {
                (*place, *selected) = (Place::Target, Some(id));
            }
        };
        if !is_wall {
            side.default_size(268.0).size_range(220.0..=420.0).show(ui, contents);
        }
        if *selected != before.1 {
            view.open();
        }
        let target = selected.and_then(|id| state.target(id));
        let mut jump = None;
        match (*place, target) {
            (Place::Alerts, _) => jump = alerts.show(ui, monitor, &state, now),
            (_, None) => empty(ui, monitor),
            (Place::Target, Some(target)) => {
                let request = target::Page { monitor, history, target, names: &state.names, now }.show(ui, view);
                *export = request.map(Export::open).or(export.take());
            }
            (Place::Overview, _) => match overview.show(ui, monitor, &state, now) {
                Some(card::Act::Open(id)) => {
                    (*place, *selected) = (Place::Target, Some(id));
                    view.open();
                }
                Some(card::Act::OpenChange(id)) => jump = Some(Jump::Change(id)),
                Some(card::Act::Export(request)) => *export = Some(Export::open(request)),
                None => {}
            },
            (Place::Board, _) => match board.show(ui, monitor, history, &state, now) {
                Some(Act::OpenChange(id)) => jump = Some(Jump::Change(id)),
                Some(Act::Export(request)) => *export = Some(Export::open(request)),
                None => {}
            },
        }
        match jump {
            Some(Jump::Change(id)) => {
                if let Some(target) = state.targets.iter().find(|target| target.routes.iter().any(|route| route.id == id)) {
                    (*place, *selected) = (Place::Target, Some(target.row.id));
                    view.open();
                    view.open_change(target, id, now);
                }
            }
            Some(Jump::Moment { target, at }) => {
                (*place, *selected) = (Place::Target, Some(target));
                view.open();
                view.open_moment(at, now);
            }
            None => {}
        }
        if export.as_mut().is_some_and(|export| !export.show(ui, studio, history, &state, now)) {
            *export = None;
        }
        if *place != before.0 {
            monitor.remember(Place::SETTING, place.name().into());
        }
    }
}

/// Nút đổi tiếng và tác giả, ở cuối cột bên trái. `history` là tệp lịch sử đo, lựa chọn được nhớ ở cạnh nó.
fn footer(ui: &mut Ui, history: &Path) {
    Panel::bottom("tác giả").frame(Frame::new().inner_margin(egui::Margin { top: 8, ..Default::default() })).show(ui, |ui| {
        let mut chosen = lang();
        ui.horizontal(|ui| languages(ui, &mut chosen));
        if chosen != lang() {
            set_lang(chosen);
            // Không ghi được thì lần mở sau phải chọn lại, chứ lần này vẫn đổi.
            let _ = history.parent().map(|dir| chosen.save(dir));
            ui.ctx().request_repaint();
        }
        ui.horizontal(|ui| {
            ui.spacing_mut().interact_size.y = 18.0;
            ui.label(RichText::new(tr!("Tác giả", "Author")).small().weak());
            let name = AUTHOR_PAGE.trim_start_matches("https://");
            ui.hyperlink_to(RichText::new(name).small(), AUTHOR_PAGE);
        });
    });
}

/// Các tiếng để chọn, mỗi tiếng gọi bằng tên của chính nó.
fn languages(ui: &mut Ui, chosen: &mut Lang) {
    ui.spacing_mut().item_spacing.x = 2.0;
    ui.spacing_mut().interact_size.y = 20.0;
    ui.spacing_mut().button_padding = vec2(7.0, 1.0);
    for lang in Lang::ALL {
        ui.selectable_value(chosen, lang, RichText::new(lang.name()).small());
    }
}

/// Ba đường đồ thị xếp chồng.
fn stacked_graphs(painter: &Painter, square: Rect, palette: &Palette) {
    for row in 0..3 {
        let y = square.top() + 2.5 + 4.8 * row as f32;
        let points = [(0.0, 1.0), (0.3, 1.0), (0.45, -1.2), (0.6, 1.0), (1.0, 1.0)];
        let points = points.map(|(x, rise)| pos2(square.left() + x * square.width(), y + rise));
        painter.add(Shape::line(points.to_vec(), Stroke::new(1.5, palette.latency)));
    }
}

/// Chọn đích vừa được thêm, và báo là vừa có đích mới. Nếu đích đang chọn đã bị xoá thì chọn đích đầu tiên.
fn choose(state: &State, selected: &mut Option<i64>, newest: &mut Option<i64>) -> bool {
    let latest = state.targets.iter().map(|target| target.row.id).max();
    let is_new = newest.is_some() && latest > *newest;
    if is_new {
        *selected = latest;
    }
    *newest = latest.max(*newest).or(Some(0));
    if !selected.is_some_and(|id| state.target(id).is_some()) {
        *selected = state.targets.first().map(|target| target.row.id);
    }
    is_new
}

fn empty(ui: &mut Ui, monitor: &Monitor) {
    CentralPanel::default().show(ui, |ui| {
        ui.add_space(ui.available_height() * 0.3);
        ui.vertical_centered(|ui| {
            ui.heading(tr!("Chưa theo dõi đích nào", "No targets yet"));
            ui.label(tr!(
                "Nhập tên miền hoặc địa chỉ IP ở ô bên trái, hoặc bắt đầu với một đích quen thuộc:",
                "Enter a domain name or an IP address in the box on the left, or start with a familiar target:"
            ));
            ui.add_space(8.0);
            for host in ["8.8.8.8", "1.1.1.1", "vnexpress.net"] {
                if ui.button(trf!("Theo dõi {host}", "Monitor {host}")).clicked() {
                    monitor.add(host, Family::Auto);
                }
            }
        });
    });
}
