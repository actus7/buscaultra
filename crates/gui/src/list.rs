//! Lista virtual de resultados.
//!
//! Não usa `ScrollArea`: com milhões de linhas a posição em pixels (f32) perde
//! precisão. A rolagem é guardada em linhas (`f64`) e só as linhas visíveis
//! são desenhadas.

use std::ops::Range;

use buscaultra_core::search::{Row, SortField};
use eframe::egui::{self, text::LayoutJob, Align, Color32, CursorIcon, FontId, Rect, Sense, Stroke, TextFormat};

use crate::format;
use crate::prefs::Prefs;
use crate::results::Results;
use crate::theme::{self, Palette};

const HEADER_H: f32 = 28.0;
const SCROLLBAR_W: f32 = 10.0;
const MIN_THUMB: f32 = 24.0;
const CELL_PAD: f32 = 10.0;
/// Seleção e listras ficam recuadas e arredondadas (estilo Finder).
const ROW_INSET: f32 = 4.0;
const ROW_RADIUS: f32 = 6.0;
const ICON_W: f32 = 22.0;
/// Recuo do menu de contexto aberto pelo teclado (fica sob o nome).
const MENU_INDENT: f32 = 40.0;
const ATTR_HIDDEN: u32 = 0x2;
/// Largura relativa mínima de uma coluna ao redimensionar.
const MIN_COL: f32 = 5.0;

#[derive(Clone, Copy, PartialEq, Eq)]
enum ColId {
    Name,
    Path,
    Size,
    Modified,
    Created,
}

struct Col {
    id: ColId,
    key: &'static str,
    label: &'static str,
    sort: SortField,
    num: bool,
    default: f32,
}

const COLS: [Col; 5] = [
    Col { id: ColId::Name, key: "name", label: "Nome", sort: SortField::Name, num: false, default: 34.0 },
    Col { id: ColId::Path, key: "path", label: "Pasta", sort: SortField::Path, num: false, default: 38.0 },
    Col { id: ColId::Size, key: "size", label: "Tamanho", sort: SortField::Size, num: true, default: 10.0 },
    Col { id: ColId::Modified, key: "modified", label: "Modificado", sort: SortField::Modified, num: true, default: 18.0 },
    Col { id: ColId::Created, key: "created", label: "Criado", sort: SortField::Created, num: true, default: 18.0 },
];

fn columns(show_created: bool) -> &'static [Col] {
    if show_created { &COLS } else { &COLS[..4] }
}

pub enum ListEvent {
    /// Duplo clique: abrir (`reveal` = Ctrl, mostrar na pasta).
    Open { index: usize, reveal: bool },
    SortChanged,
    /// Arrastar a seleção para fora da janela.
    DragOut,
    SelectionChanged,
    /// Faixa visível (para pedir páginas que faltam).
    Visible(Range<usize>),
}

#[derive(Default)]
pub struct ListState {
    /// Primeira linha visível (fracionária).
    top: f64,
    /// Linhas inteiras que cabem na área visível.
    pub page_rows: usize,
    pressed: Option<usize>,
    scroll_drag: Option<(f32, f64)>,
    /// A lista tem o foco do teclado (atualizado a cada quadro).
    pub focused: bool,
    /// Pedidos para o próximo quadro.
    pub want_focus: bool,
    pub open_menu: bool,
    /// Menu aberto pelo teclado: fica na linha do cursor, não no ponteiro.
    menu_at: Option<egui::Pos2>,
}

impl ListState {
    pub fn reset(&mut self) {
        self.top = 0.0;
    }

    /// Rola o mínimo para `i` ficar visível.
    pub fn ensure_visible(&mut self, i: usize) {
        let i = i as f64;
        let rows = self.page_rows.max(1) as f64;
        if i < self.top {
            self.top = i;
        } else if i + 1.0 > self.top + rows {
            self.top = i + 1.0 - rows;
        }
    }
}

pub struct ListInput<'a> {
    pub results: &'a mut Results,
    pub prefs: &'a mut Prefs,
    /// Ícone por linha (textura já carregada), se houver.
    pub icon: &'a dyn Fn(&Row) -> Option<egui::TextureId>,
}

/// Desenha a lista inteira no espaço disponível. `menu` monta o menu de contexto.
pub fn show(ui: &mut egui::Ui, state: &mut ListState, input: ListInput<'_>, menu: impl FnOnce(&mut egui::Ui)) -> Vec<ListEvent> {
    let ListInput { results, prefs, icon } = input;
    let p = theme::palette(ui.ctx());
    let row_h = prefs.density.row_height();
    let full = ui.available_rect_before_wrap();
    ui.allocate_rect(full, Sense::hover());
    let header = Rect::from_min_size(full.min, egui::vec2(full.width(), HEADER_H));
    let body = Rect::from_min_max(egui::pos2(full.left(), header.bottom()), full.max);
    let rows_rect = Rect::from_min_max(body.min, egui::pos2(body.right() - SCROLLBAR_W, body.bottom()));
    let cols = columns(prefs.show_created);
    let xs = column_edges(cols, prefs, rows_rect.left(), rows_rect.width());

    let mut events = Vec::new();
    header_ui(ui, &p, header, cols, &xs, prefs, &mut events);

    state.page_rows = ((rows_rect.height() / row_h).floor() as usize).max(1);
    let max_top = results.total.saturating_sub(state.page_rows) as f64;

    let resp = ui.interact(rows_rect, ui.make_persistent_id("lista-linhas"), Sense::click_and_drag());
    if std::mem::take(&mut state.want_focus) {
        resp.request_focus();
    }
    state.focused = resp.has_focus();
    if resp.hovered() {
        let dy = ui.input(|i| i.smooth_scroll_delta.y);
        state.top -= f64::from(dy / row_h);
    }
    scrollbar(ui, &p, body, results.total, state, max_top);
    state.top = state.top.clamp(0.0, max_top);

    let first = state.top.floor() as usize;
    let offset = (state.top - first as f64) as f32 * row_h;
    let visible = ((rows_rect.height() + offset) / row_h).ceil() as usize + 1;
    let last = (first + visible).min(results.total);
    events.push(ListEvent::Visible(first..last));

    let hit = ui.input(|i| i.pointer.interact_pos()).filter(|pos| rows_rect.contains(*pos)).and_then(|pos| {
        let i = first + ((pos.y - rows_rect.top() + offset) / row_h).floor() as usize;
        (i < results.total && results.row(i).is_some()).then_some(i)
    });
    pointer(ui, &resp, state, results, hit, &mut events);

    let painter = ui.painter_at(rows_rect);
    for i in first..last {
        let y = rows_rect.top() + (i - first) as f32 * row_h - offset;
        let rect = Rect::from_min_size(egui::pos2(rows_rect.left(), y), egui::vec2(rows_rect.width(), row_h));
        let selected = results.selected.contains(&i);
        let pill = rect.shrink2(egui::vec2(ROW_INSET, 1.0));
        if i % 2 == 1 {
            painter.rect_filled(pill, ROW_RADIUS, p.stripe);
        }
        if selected {
            // Com foco, tingida do destaque; sem foco, cinza (como no Finder).
            painter.rect_filled(pill, ROW_RADIUS, if state.focused { p.sel } else { p.surface3 });
        } else if resp.hover_pos().is_some_and(|h| rect.contains(h)) {
            painter.rect_filled(pill, ROW_RADIUS, p.hover);
        }
        if results.cursor == Some(i) && state.focused {
            painter.rect_stroke(pill, ROW_RADIUS, Stroke::new(1.0, p.sel_line), egui::StrokeKind::Inside);
        }
        if let Some(row) = results.row(i) {
            row_ui(&painter, &p, rect, cols, &xs, row, results, prefs, icon);
        }
    }
    if results.total > 0 {
        let id = egui::Popup::default_response_id(&resp);
        if std::mem::take(&mut state.open_menu) {
            // `open_id` não guarda posição e o menu de contexto, ancorado no
            // ponteiro, não apareceria: ancora na linha do cursor.
            let i = results.cursor.unwrap_or(first).clamp(first, last.saturating_sub(1));
            let y = rows_rect.top() + (i - first + 1) as f32 * row_h - offset;
            state.menu_at = Some(egui::pos2(rows_rect.left() + MENU_INDENT, y.clamp(rows_rect.top(), rows_rect.bottom())));
            egui::Popup::open_id(ui.ctx(), id);
        }
        if resp.secondary_clicked() || !egui::Popup::is_id_open(ui.ctx(), id) {
            state.menu_at = None;
        }
        match state.menu_at {
            Some(at) => {
                egui::Popup::context_menu(&resp).at_position(at).show(menu);
            }
            None => {
                resp.context_menu(menu);
            }
        }
    }
    events
}

/// Bordas x de cada coluna (`cols.len() + 1` valores).
fn column_edges(cols: &[Col], prefs: &Prefs, left: f32, width: f32) -> Vec<f32> {
    let ws: Vec<f32> = cols.iter().map(|c| prefs.widths.get(c.key).copied().unwrap_or(c.default)).collect();
    let sum: f32 = ws.iter().sum();
    let mut x = left;
    let mut out = vec![x];
    for w in ws {
        x += width * w / sum;
        out.push(x);
    }
    out
}

fn header_ui(ui: &mut egui::Ui, p: &Palette, rect: Rect, cols: &[Col], xs: &[f32], prefs: &mut Prefs, events: &mut Vec<ListEvent>) {
    let painter = ui.painter_at(rect);
    painter.hline(rect.x_range(), rect.bottom() - 0.5, Stroke::new(1.0, p.line));
    let font = theme::semibold(12.0);
    for (k, col) in cols.iter().enumerate() {
        let cell = Rect::from_x_y_ranges(xs[k]..=xs[k + 1], rect.y_range());
        let resp = ui.interact(cell, ui.make_persistent_id(("lista-th", col.key)), Sense::click());
        let sorted = prefs.sort == col.sort;
        let color = if sorted || resp.hovered() { p.text2 } else { p.text3 };
        let align = if col.num { Align::RIGHT } else { Align::LEFT };
        let mut job = simple_job(col.label, font.clone(), color);
        if sorted {
            let chevron = if prefs.descending { theme::icon::CHEVRON } else { theme::icon::CHEVRON_UP };
            job.append(&format!("  {chevron}"), 0.0, TextFormat { font_id: theme::icon_font(9.0), color, valign: Align::Center, ..Default::default() });
        }
        cell_text(&painter, cell, job, align);
        if resp.clicked() {
            if sorted {
                prefs.descending = !prefs.descending;
            } else {
                prefs.sort = col.sort;
                prefs.descending = col.num; // tamanho/datas: maiores/recentes primeiro
            }
            events.push(ListEvent::SortChanged);
        }
        // Alça para redimensionar entre esta coluna e a próxima.
        if k + 1 < cols.len() {
            let grip = Rect::from_center_size(egui::pos2(xs[k + 1], rect.center().y), egui::vec2(8.0, rect.height()));
            let g = ui.interact(grip, ui.make_persistent_id(("lista-grip", col.key)), Sense::drag()).on_hover_cursor(CursorIcon::ResizeColumn);
            // Divisória só aparece ao passar o mouse na alça.
            if g.hovered() || g.dragged() {
                painter.vline(xs[k + 1], rect.y_range().shrink(7.0), Stroke::new(1.0, p.line));
            }
            if g.dragged() {
                resize(cols, k, g.drag_delta().x, xs, prefs);
            }
        }
    }
}

fn resize(cols: &[Col], k: usize, dx: f32, xs: &[f32], prefs: &mut Prefs) {
    let get = |c: &Col| prefs.widths.get(c.key).copied().unwrap_or(c.default);
    let sum: f32 = cols.iter().map(get).sum();
    let total_px = xs[xs.len() - 1] - xs[0];
    let (a, b) = (get(&cols[k]), get(&cols[k + 1]));
    let na = (a + dx / total_px * sum).clamp(MIN_COL, a + b - MIN_COL);
    prefs.widths.insert(cols[k].key.into(), na);
    prefs.widths.insert(cols[k + 1].key.into(), a + b - na);
}

fn pointer(
    ui: &egui::Ui,
    resp: &egui::Response,
    state: &mut ListState,
    results: &mut Results,
    hit: Option<usize>,
    events: &mut Vec<ListEvent>,
) {
    let (pressed, released, mods) = ui.input(|i| (i.pointer.primary_pressed(), i.pointer.primary_released(), i.modifiers));
    if pressed && resp.hovered() {
        resp.request_focus();
        state.pressed = hit;
        if let Some(i) = hit {
            results.click(i, mods.ctrl, mods.shift);
            events.push(ListEvent::SelectionChanged);
        }
    }
    if resp.drag_started_by(egui::PointerButton::Primary) && state.pressed.is_some_and(|i| results.selected.contains(&i)) {
        state.pressed = None;
        events.push(ListEvent::DragOut);
    }
    if released {
        if let (Some(i), Some(h)) = (state.pressed.take(), hit) {
            if i == h {
                results.release(i, mods.ctrl, mods.shift);
                events.push(ListEvent::SelectionChanged);
            }
        }
    }
    if resp.double_clicked() {
        if let Some(i) = hit {
            events.push(ListEvent::Open { index: i, reveal: mods.ctrl });
        }
    }
    if resp.secondary_clicked() {
        resp.request_focus();
        if let Some(i) = hit {
            if !results.selected.contains(&i) {
                results.select_only(i);
                events.push(ListEvent::SelectionChanged);
            }
        }
    }
}

fn scrollbar(ui: &egui::Ui, p: &Palette, body: Rect, total: usize, state: &mut ListState, max_top: f64) {
    let track = Rect::from_min_max(egui::pos2(body.right() - SCROLLBAR_W, body.top()), body.max);
    if max_top <= 0.0 {
        return;
    }
    let thumb_h = (track.height() * state.page_rows as f32 / total as f32).max(MIN_THUMB).min(track.height());
    let room = (track.height() - thumb_h).max(1.0);
    let resp = ui.interact(track, ui.make_persistent_id("lista-rolagem"), Sense::click_and_drag());
    if let Some(pos) = resp.interact_pointer_pos() {
        if resp.drag_started() || resp.clicked() {
            let thumb_y = track.top() + room * (state.top / max_top) as f32;
            // Clique fora do polegar: pula para a posição; dentro: arrasta a partir dali.
            if !(thumb_y..=thumb_y + thumb_h).contains(&pos.y) {
                state.top = f64::from(((pos.y - track.top() - thumb_h / 2.0) / room).clamp(0.0, 1.0)) * max_top;
            }
            state.scroll_drag = Some((pos.y, state.top));
        } else if let Some((y0, top0)) = state.scroll_drag {
            state.top = top0 + f64::from((pos.y - y0) / room) * max_top;
        }
    }
    if !resp.dragged() {
        state.scroll_drag = None;
    }
    let thumb_y = track.top() + room * (state.top.clamp(0.0, max_top) / max_top) as f32;
    let thumb = Rect::from_min_size(egui::pos2(track.left() + 2.0, thumb_y), egui::vec2(SCROLLBAR_W - 4.0, thumb_h));
    let color = if resp.hovered() || resp.dragged() { p.text3 } else { p.surface3 };
    ui.painter().rect_filled(thumb, 3.0, color);
}

#[allow(clippy::too_many_arguments)]
fn row_ui(
    painter: &egui::Painter,
    p: &Palette,
    rect: Rect,
    cols: &[Col],
    xs: &[f32],
    row: &Row,
    results: &Results,
    prefs: &Prefs,
    icon: &dyn Fn(&Row) -> Option<egui::TextureId>,
) {
    let dim = row.attrs & ATTR_HIDDEN != 0;
    let fg = |c: Color32| if dim { c.gamma_multiply(0.6) } else { c };
    let ui_font = FontId::proportional(theme::UI_SIZE);
    let data = theme::data_font(12.0);
    for (k, col) in cols.iter().enumerate() {
        let cell = Rect::from_x_y_ranges(xs[k]..=xs[k + 1], rect.y_range());
        match col.id {
            ColId::Name => {
                let icon_rect = Rect::from_center_size(egui::pos2(cell.left() + CELL_PAD + 8.0, cell.center().y), egui::vec2(16.0, 16.0));
                match icon(row) {
                    Some(tex) => {
                        let uv = Rect::from_min_max(egui::pos2(0.0, 0.0), egui::pos2(1.0, 1.0));
                        painter.image(tex, icon_rect, uv, if dim { Color32::from_white_alpha(150) } else { Color32::WHITE });
                    }
                    None => {
                        let glyph = if row.is_dir { theme::icon::FOLDER } else { theme::icon::DOC };
                        let color = if row.is_dir { p.warn } else { p.text3 };
                        painter.text(icon_rect.center(), egui::Align2::CENTER_CENTER, glyph, theme::icon_font(14.0), fg(color));
                    }
                }
                let text = Rect::from_x_y_ranges(cell.left() + ICON_W..=cell.right(), cell.y_range());
                let job = highlighted(&row.name, &results.highlights, ui_font.clone(), fg(p.text), p);
                cell_text(painter, text, job, Align::LEFT);
            }
            ColId::Path => {
                let terms: &[String] = if prefs.options.match_path { &results.highlights } else { &[] };
                cell_text(painter, cell, highlighted(&row.path, terms, ui_font.clone(), fg(p.text2), p), Align::LEFT);
            }
            ColId::Size => {
                let text = if row.is_dir { String::new() } else { format::size(row.size) };
                cell_text(painter, cell, simple_job(&text, data.clone(), fg(p.text2)), Align::RIGHT);
            }
            ColId::Modified | ColId::Created => {
                let ms = if col.id == ColId::Modified { row.modified } else { row.created };
                cell_text(painter, cell, simple_job(&format::date_short(ms), data.clone(), fg(p.text2)), Align::RIGHT);
            }
        }
    }
}

fn simple_job(text: &str, font: FontId, color: Color32) -> LayoutJob {
    LayoutJob::simple_singleline(text.to_owned(), font, color)
}

fn highlighted(text: &str, terms: &[String], font: FontId, color: Color32, p: &Palette) -> LayoutJob {
    let plain = TextFormat { font_id: font.clone(), color, ..Default::default() };
    let mark = TextFormat { font_id: font, color: p.mark_fg, background: p.mark_bg, ..Default::default() };
    let mut job = LayoutJob::default();
    let mut pos = 0;
    for (s, e) in format::marks(text, terms) {
        job.append(&text[pos..s], 0.0, plain.clone());
        job.append(&text[s..e], 0.0, mark.clone());
        pos = e;
    }
    job.append(&text[pos..], 0.0, plain);
    job
}

/// Texto em uma linha, cortado com "…" e centralizado na vertical.
fn cell_text(painter: &egui::Painter, cell: Rect, mut job: LayoutJob, align: Align) {
    let inner = cell.shrink2(egui::vec2(CELL_PAD, 0.0));
    if inner.width() <= 0.0 {
        return;
    }
    job.wrap = egui::text::TextWrapping { max_width: inner.width(), max_rows: 1, break_anywhere: true, overflow_character: Some('…') };
    job.halign = Align::LEFT;
    let galley = painter.layout_job(job);
    let x = match align {
        Align::RIGHT => inner.right() - galley.size().x,
        _ => inner.left(),
    };
    let y = inner.center().y - galley.size().y / 2.0;
    painter.galley(egui::pos2(x, y), galley, Color32::PLACEHOLDER);
}
