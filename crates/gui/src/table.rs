//! Tabela virtual genérica: cabeçalho com ordenação e alça de largura, linhas
//! só nas faixas visíveis e rolagem em linhas (`f64`).
//!
//! A tabela não sabe o que é uma linha: quem tem os dados implementa
//! `TableSource`. Cliques e arrastes viram `TableEvent`, e o dono decide o que
//! cada um significa.
//!
//! Não usa `ScrollArea`: com milhões de linhas a posição em pixels (f32) perde
//! precisão.

use std::collections::HashMap;
use std::ops::Range;

use eframe::egui::{self, text::LayoutJob, text::TextWrapping, Align, Align2, Color32, CursorIcon, FontId, Painter, Pos2, Rect, Sense, Stroke, TextFormat};

use crate::theme::{self, Palette};

const HEADER_H: f32 = 28.0;
const HEADER_SIZE: f32 = 12.0;
const CHEVRON_SIZE: f32 = 9.0;
const SCROLLBAR_W: f32 = 10.0;
const MIN_THUMB: f32 = 24.0;
const THUMB_RADIUS: f32 = 3.0;
const CELL_PAD: f32 = 10.0;
/// Seleção e listras ficam recuadas e arredondadas (estilo Finder).
const ROW_INSET: f32 = 4.0;
const ROW_RADIUS: f32 = 6.0;
/// Ícone à esquerda da célula; o texto recua `LEAD_W` quando há ícone.
const LEAD_SIZE: f32 = 16.0;
const LEAD_W: f32 = 22.0;
const LEAD_GLYPH: f32 = 14.0;
/// Coluna de árvore: seta à esquerda, ícone depois, texto a partir de `TREE_W`.
const TREE_W: f32 = 40.0;
const TREE_CHEVRON_X: f32 = 13.0;
const TREE_ICON_X: f32 = 34.0;
const TREE_CHEVRON_SIZE: f32 = 9.0;
/// Recuo do menu de contexto aberto pelo teclado (fica sob o nome).
const MENU_INDENT: f32 = 40.0;
/// Largura relativa mínima de uma coluna ao redimensionar.
const MIN_COL: f32 = 5.0;
/// Alça de redimensionamento entre duas colunas.
const GRIP_W: f32 = 8.0;

/// Coluna da tabela. `key` identifica a coluna (larguras em prefs e eventos).
pub struct Column {
    pub key: &'static str,
    pub title: &'static str,
    pub default: f32,
    /// Texto alinhado à direita.
    pub numeric: bool,
}

/// Ícone à esquerda do texto de uma célula.
pub enum Lead {
    Image(egui::TextureId, Color32),
    Glyph(&'static str, Color32),
    /// Nó de árvore: seta opcional (só nos que têm filhos) e ícone logo depois. O texto recua
    /// `TREE_W`, igual em todas as linhas, para que as filhas fiquem alinhadas.
    Tree { chevron: Option<(&'static str, Color32)>, icon: Option<(egui::TextureId, Color32)> },
}

/// Conteúdo de uma célula já pronto para desenhar.
pub struct Cell {
    pub job: LayoutJob,
    pub right: bool,
    pub lead: Option<Lead>,
}

/// Fonte das linhas. `None` em `cell` significa linha ainda não carregada.
pub trait TableSource {
    fn total(&self) -> usize;
    fn loaded(&self, row: usize) -> bool;
    fn selected(&self, row: usize) -> bool;
    fn cursor(&self) -> Option<usize>;
    fn cell(&self, row: usize, key: &str, p: &Palette) -> Option<Cell>;
    /// Dica ao passar sobre a célula (`None` = sem dica).
    fn tooltip(&self, _row: usize, _key: &str) -> Option<String> {
        None
    }
}

pub struct TableConfig<'a> {
    /// Identifica a tabela (prefixo das larguras em `widths`).
    pub id: &'a str,
    pub cols: &'a [Column],
    /// Coluna ordenada e se é decrescente.
    pub sort: Option<(&'a str, bool)>,
    pub row_h: f32,
}

/// O que aconteceu na tabela. Seleção e ordenação ficam com o dono dos dados.
#[derive(Debug, Clone, PartialEq)]
pub enum TableEvent {
    Sort(&'static str),
    /// Faixa de linhas desenhada (para pedir o que falta).
    Visible(Range<usize>),
    Pressed { row: usize, ctrl: bool, shift: bool },
    Released { row: usize, ctrl: bool, shift: bool },
    /// Arrasto iniciado a partir da linha pressionada.
    DragStarted(usize),
    /// Duplo clique.
    Activated { row: usize, ctrl: bool },
    SecondaryClicked(usize),
}

#[derive(Default)]
pub struct TableState {
    /// Primeira linha visível (fracionária).
    top: f64,
    /// Linhas inteiras que cabem na área visível.
    pub page_rows: usize,
    pressed: Option<usize>,
    scroll_drag: Option<(f32, f64)>,
    /// A tabela tem o foco do teclado (atualizado a cada quadro).
    pub focused: bool,
    /// Pedidos para o próximo quadro.
    pub want_focus: bool,
    pub open_menu: bool,
    /// Menu aberto pelo teclado: fica na linha do cursor, não no ponteiro.
    menu_at: Option<Pos2>,
}

impl TableState {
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

/// Geometria de uma passada de desenho.
struct Grid<'a> {
    rect: Rect,
    row_h: f32,
    first: usize,
    last: usize,
    offset: f32,
    /// Bordas x das colunas (`cols.len() + 1` valores).
    xs: &'a [f32],
    cols: &'a [Column],
}

impl Grid<'_> {
    fn y(&self, i: usize) -> f32 {
        self.rect.top() + (i - self.first) as f32 * self.row_h - self.offset
    }
}

/// Desenha a tabela inteira no espaço disponível e devolve o que o usuário fez.
pub fn show<S: TableSource>(
    ui: &mut egui::Ui,
    state: &mut TableState,
    cfg: &TableConfig<'_>,
    src: &S,
    widths: &mut HashMap<String, f32>,
    menu: impl FnOnce(&mut egui::Ui),
) -> Vec<TableEvent> {
    let p = theme::palette(ui.ctx());
    let row_h = cfg.row_h;
    let full = ui.available_rect_before_wrap();
    ui.allocate_rect(full, Sense::hover());
    let header = Rect::from_min_size(full.min, egui::vec2(full.width(), HEADER_H));
    let body = Rect::from_min_max(egui::pos2(full.left(), header.bottom()), full.max);
    let rows_rect = Rect::from_min_max(body.min, egui::pos2(body.right() - SCROLLBAR_W, body.bottom()));
    let xs = column_edges(cfg, widths, rows_rect.left(), rows_rect.width());

    let mut events = Vec::new();
    header_ui(ui, &p, header, cfg, &xs, widths, &mut events);

    state.page_rows = ((rows_rect.height() / row_h).floor() as usize).max(1);
    let total = src.total();
    let max_top = total.saturating_sub(state.page_rows) as f64;

    let resp = ui.interact(rows_rect, ui.make_persistent_id(("tabela-linhas", cfg.id)), Sense::click_and_drag());
    if std::mem::take(&mut state.want_focus) {
        resp.request_focus();
    }
    state.focused = resp.has_focus();
    if resp.hovered() {
        let dy = ui.input(|i| i.smooth_scroll_delta.y);
        state.top -= f64::from(dy / row_h);
    }
    scrollbar(ui, &p, body, cfg.id, total, state, max_top);
    state.top = state.top.clamp(0.0, max_top);

    let first = state.top.floor() as usize;
    let offset = (state.top - first as f64) as f32 * row_h;
    let visible = ((rows_rect.height() + offset) / row_h).ceil() as usize + 1;
    let last = (first + visible).min(total);
    events.push(TableEvent::Visible(first..last));

    let hit = ui.input(|i| i.pointer.interact_pos()).filter(|pos| rows_rect.contains(*pos)).and_then(|pos| {
        let i = first + ((pos.y - rows_rect.top() + offset) / row_h).floor() as usize;
        (i < total && src.loaded(i)).then_some(i)
    });
    pointer(ui, &resp, state, hit, &mut events);

    let grid = Grid { rect: rows_rect, row_h, first, last, offset, xs: &xs, cols: cfg.cols };
    let painter = ui.painter_at(rows_rect);
    paint_rows(&painter, &p, &grid, src, state.focused, resp.hover_pos());
    if let Some(text) = hit.and_then(|i| tooltip_at(ui, &grid, src, i)) {
        resp.clone().on_hover_text(text);
    }
    if total > 0 {
        menu_ui(ui, state, &resp, &grid, src, menu);
    }
    events
}

/// Dica da célula da linha `row` sob o ponteiro (a coluna é a que contém o x do ponteiro).
fn tooltip_at<S: TableSource>(ui: &egui::Ui, grid: &Grid<'_>, src: &S, row: usize) -> Option<String> {
    let x = ui.input(|i| i.pointer.interact_pos())?.x;
    let k = grid.xs.windows(2).position(|w| (w[0]..w[1]).contains(&x))?;
    src.tooltip(row, grid.cols[k].key)
}

fn menu_ui<S: TableSource>(
    ui: &egui::Ui,
    state: &mut TableState,
    resp: &egui::Response,
    grid: &Grid<'_>,
    src: &S,
    menu: impl FnOnce(&mut egui::Ui),
) {
    let id = egui::Popup::default_response_id(resp);
    if std::mem::take(&mut state.open_menu) {
        // `open_id` não guarda posição e o menu de contexto, ancorado no
        // ponteiro, não apareceria: ancora na linha do cursor.
        let i = src.cursor().unwrap_or(grid.first).clamp(grid.first, grid.last.saturating_sub(1));
        let y = (grid.y(i) + grid.row_h).clamp(grid.rect.top(), grid.rect.bottom());
        state.menu_at = Some(egui::pos2(grid.rect.left() + MENU_INDENT, y));
        egui::Popup::open_id(ui.ctx(), id);
    }
    if resp.secondary_clicked() || !egui::Popup::is_id_open(ui.ctx(), id) {
        state.menu_at = None;
    }
    match state.menu_at {
        Some(at) => {
            egui::Popup::context_menu(resp).at_position(at).show(menu);
        }
        None => {
            resp.context_menu(menu);
        }
    }
}

/// Bordas x a partir das larguras (proporcionais, ocupam `width`).
fn edges(ws: &[f32], left: f32, width: f32) -> Vec<f32> {
    let sum: f32 = ws.iter().sum();
    let mut x = left;
    let mut out = vec![x];
    for w in ws {
        x += width * w / sum;
        out.push(x);
    }
    out
}

fn column_edges(cfg: &TableConfig<'_>, widths: &HashMap<String, f32>, left: f32, width: f32) -> Vec<f32> {
    let ws: Vec<f32> = cfg.cols.iter().map(|c| width_of(widths, cfg.id, c)).collect();
    edges(&ws, left, width)
}

fn width_key(id: &str, col: &Column) -> String {
    format!("{id}.{}", col.key)
}

/// Largura salva, se for válida (finita e não menor que o mínimo); senão, a padrão.
/// Prefs editado à mão não pode produzir NaN nem divisão por zero.
fn width_of(widths: &HashMap<String, f32>, id: &str, col: &Column) -> f32 {
    widths
        .get(&width_key(id, col))
        .copied()
        .filter(|w| w.is_finite() && *w >= MIN_COL)
        .unwrap_or(col.default)
}

fn header_ui(
    ui: &mut egui::Ui,
    p: &Palette,
    rect: Rect,
    cfg: &TableConfig<'_>,
    xs: &[f32],
    widths: &mut HashMap<String, f32>,
    events: &mut Vec<TableEvent>,
) {
    let painter = ui.painter_at(rect);
    painter.hline(rect.x_range(), rect.bottom() - 0.5, Stroke::new(1.0, p.line));
    let font = theme::semibold(HEADER_SIZE);
    for (k, col) in cfg.cols.iter().enumerate() {
        let cell = Rect::from_x_y_ranges(xs[k]..=xs[k + 1], rect.y_range());
        let resp = ui.interact(cell, ui.make_persistent_id(("tabela-th", cfg.id, col.key)), Sense::click());
        let desc = match cfg.sort {
            Some((key, desc)) if key == col.key => Some(desc),
            _ => None,
        };
        let color = if desc.is_some() || resp.hovered() { p.text2 } else { p.text3 };
        let align_right = col.numeric;
        let mut job = simple_job(col.title, font.clone(), color);
        if let Some(desc) = desc {
            let chevron = if desc { theme::icon::CHEVRON } else { theme::icon::CHEVRON_UP };
            job.append(&format!("  {chevron}"), 0.0, TextFormat { font_id: theme::icon_font(CHEVRON_SIZE), color, valign: Align::Center, ..Default::default() });
        }
        cell_text(&painter, cell, job, align_right);
        if resp.clicked() {
            events.push(TableEvent::Sort(col.key));
        }
        // Alça para redimensionar entre esta coluna e a próxima.
        if k + 1 < cfg.cols.len() {
            let grip = Rect::from_center_size(egui::pos2(xs[k + 1], rect.center().y), egui::vec2(GRIP_W, rect.height()));
            let g = ui.interact(grip, ui.make_persistent_id(("tabela-grip", cfg.id, col.key)), Sense::drag()).on_hover_cursor(CursorIcon::ResizeColumn);
            // Divisória só aparece ao passar o mouse na alça.
            if g.hovered() || g.dragged() {
                painter.vline(xs[k + 1], rect.y_range().shrink(7.0), Stroke::new(1.0, p.line));
            }
            if g.dragged() {
                resize(cfg, k, g.drag_delta().x, xs, widths);
            }
        }
    }
}

/// Passa `dx` pixels da coluna `k` para a `k + 1`, sem tirar a soma nem passar do mínimo.
fn resize(cfg: &TableConfig<'_>, k: usize, dx: f32, xs: &[f32], widths: &mut HashMap<String, f32>) {
    let ws: Vec<f32> = cfg.cols.iter().map(|c| width_of(widths, cfg.id, c)).collect();
    let sum: f32 = ws.iter().sum();
    let total_px = xs[xs.len() - 1] - xs[0];
    let (a, b) = (ws[k], ws[k + 1]);
    if total_px <= 0.0 {
        return;
    }
    // `max().min()` e não `clamp`: com a + b < 2 * MIN_COL, `clamp` entraria em pânico.
    let na = (a + dx / total_px * sum).max(MIN_COL).min(a + b - MIN_COL);
    widths.insert(width_key(cfg.id, &cfg.cols[k]), na);
    widths.insert(width_key(cfg.id, &cfg.cols[k + 1]), a + b - na);
}

fn pointer(ui: &egui::Ui, resp: &egui::Response, state: &mut TableState, hit: Option<usize>, events: &mut Vec<TableEvent>) {
    let (pressed, released, mods) = ui.input(|i| (i.pointer.primary_pressed(), i.pointer.primary_released(), i.modifiers));
    if pressed && resp.hovered() {
        resp.request_focus();
        state.pressed = hit;
        if let Some(row) = hit {
            events.push(TableEvent::Pressed { row, ctrl: mods.ctrl, shift: mods.shift });
        }
    }
    if resp.drag_started_by(egui::PointerButton::Primary) {
        if let Some(row) = state.pressed.take() {
            events.push(TableEvent::DragStarted(row));
        }
    }
    if released {
        if let (Some(row), Some(h)) = (state.pressed.take(), hit) {
            if row == h {
                events.push(TableEvent::Released { row, ctrl: mods.ctrl, shift: mods.shift });
            }
        }
    }
    if resp.double_clicked() {
        if let Some(row) = hit {
            events.push(TableEvent::Activated { row, ctrl: mods.ctrl });
        }
    }
    if resp.secondary_clicked() {
        resp.request_focus();
        if let Some(row) = hit {
            events.push(TableEvent::SecondaryClicked(row));
        }
    }
}

fn scrollbar(ui: &egui::Ui, p: &Palette, body: Rect, id: &str, total: usize, state: &mut TableState, max_top: f64) {
    let track = Rect::from_min_max(egui::pos2(body.right() - SCROLLBAR_W, body.top()), body.max);
    if max_top <= 0.0 {
        return;
    }
    let thumb_h = (track.height() * state.page_rows as f32 / total as f32).max(MIN_THUMB).min(track.height());
    let room = (track.height() - thumb_h).max(1.0);
    let resp = ui.interact(track, ui.make_persistent_id(("tabela-rolagem", id)), Sense::click_and_drag());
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
    ui.painter().rect_filled(thumb, THUMB_RADIUS, color);
}

fn paint_rows<S: TableSource>(painter: &Painter, p: &Palette, g: &Grid<'_>, src: &S, focused: bool, hover: Option<Pos2>) {
    // Calculado uma vez por quadro: `cursor()` pode ser uma busca linear sobre todas as linhas.
    let cursor = if focused { src.cursor() } else { None };
    for i in g.first..g.last {
        let rect = Rect::from_min_size(egui::pos2(g.rect.left(), g.y(i)), egui::vec2(g.rect.width(), g.row_h));
        let pill = rect.shrink2(egui::vec2(ROW_INSET, 1.0));
        if i % 2 == 1 {
            painter.rect_filled(pill, ROW_RADIUS, p.stripe);
        }
        if src.selected(i) {
            // Com foco, tingida do destaque; sem foco, cinza (como no Finder).
            painter.rect_filled(pill, ROW_RADIUS, if focused { p.sel } else { p.surface3 });
        } else if hover.is_some_and(|h| rect.contains(h)) {
            painter.rect_filled(pill, ROW_RADIUS, p.hover);
        }
        if cursor == Some(i) {
            painter.rect_stroke(pill, ROW_RADIUS, Stroke::new(1.0, p.sel_line), egui::StrokeKind::Inside);
        }
        paint_cells(painter, p, g, src, rect, i);
    }
}

fn paint_cells<S: TableSource>(painter: &Painter, p: &Palette, g: &Grid<'_>, src: &S, rect: Rect, i: usize) {
    for (k, col) in g.cols.iter().enumerate() {
        let Some(cell) = src.cell(i, col.key, p) else { continue };
        let span = Rect::from_x_y_ranges(g.xs[k]..=g.xs[k + 1], rect.y_range());
        let text = match &cell.lead {
            Some(lead) => {
                draw_lead(painter, span, lead);
                Rect::from_x_y_ranges(span.left() + lead_width(lead)..=span.right(), span.y_range())
            }
            None => span,
        };
        cell_text(painter, text, cell.job, cell.right);
    }
}

fn lead_width(lead: &Lead) -> f32 {
    match lead {
        Lead::Tree { .. } => TREE_W,
        Lead::Image(..) | Lead::Glyph(..) => LEAD_W,
    }
}

fn draw_lead(painter: &Painter, span: Rect, lead: &Lead) {
    let center = egui::pos2(span.left() + CELL_PAD + LEAD_SIZE / 2.0, span.center().y);
    match lead {
        Lead::Image(tex, tint) => draw_image(painter, center, *tex, *tint),
        Lead::Glyph(glyph, color) => {
            painter.text(center, Align2::CENTER_CENTER, glyph, theme::icon_font(LEAD_GLYPH), *color);
        }
        Lead::Tree { chevron, icon } => {
            let y = span.center().y;
            if let Some((glyph, color)) = chevron {
                let at = egui::pos2(span.left() + TREE_CHEVRON_X, y);
                painter.text(at, Align2::CENTER_CENTER, glyph, theme::icon_font(TREE_CHEVRON_SIZE), *color);
            }
            if let Some((tex, tint)) = icon {
                draw_image(painter, egui::pos2(span.left() + TREE_ICON_X, y), *tex, *tint);
            }
        }
    }
}

fn draw_image(painter: &Painter, center: Pos2, tex: egui::TextureId, tint: Color32) {
    let uv = Rect::from_min_max(egui::pos2(0.0, 0.0), egui::pos2(1.0, 1.0));
    painter.image(tex, Rect::from_center_size(center, egui::vec2(LEAD_SIZE, LEAD_SIZE)), uv, tint);
}

/// Texto simples de uma linha, sem quebra.
pub fn simple_job(text: &str, font: FontId, color: Color32) -> LayoutJob {
    LayoutJob::simple_singleline(text.to_owned(), font, color)
}

/// Texto em uma linha, cortado com "…" e centralizado na vertical.
fn cell_text(painter: &Painter, cell: Rect, mut job: LayoutJob, right: bool) {
    let inner = cell.shrink2(egui::vec2(CELL_PAD, 0.0));
    if inner.width() <= 0.0 {
        return;
    }
    job.wrap = TextWrapping { max_width: inner.width(), max_rows: 1, break_anywhere: true, overflow_character: Some('…') };
    job.halign = Align::LEFT;
    let galley = painter.layout_job(job);
    let x = if right { inner.right() - galley.size().x } else { inner.left() };
    let y = inner.center().y - galley.size().y / 2.0;
    painter.galley(egui::pos2(x, y), galley, Color32::PLACEHOLDER);
}

pub mod csv;

#[cfg(test)]
mod tests;
