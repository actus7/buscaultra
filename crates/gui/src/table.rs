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

use buscaultra_view::sort::SortSpec;

use crate::theme::{self, Palette};
use crate::widgets::{entries_ui, MenuEntry};

mod columns;
mod draw;
mod input;

pub use input::MenuTarget;
pub use columns::fit_columns;
use columns::{column_edges, resize};
#[cfg(test)]
use columns::{edges, px_widths, width_of};
pub use draw::simple_job;
use draw::{header_ui, paint_rows};
use input::{menu_ui, pointer, scrollbar, tooltip_at};

const HEADER_H: f32 = 28.0;
const HEADER_SIZE: f32 = 12.0;
const CHEVRON_SIZE: f32 = 9.0;
/// Número da prioridade ao lado da seta, quando há várias colunas ordenadas.
const RANK_SIZE: f32 = 9.5;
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
    /// Largura mínima em pixels: abaixo disso a coluna não é desenhada (ver `fit_columns`).
    pub min_w: f32,
    /// Prioridade ao caber: a de 0 é a primeira a sumir na janela estreita.
    pub prio: u8,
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
    /// Colunas ordenadas, em ordem de prioridade (seta e número no cabeçalho).
    pub sort: &'a SortSpec<&'static str>,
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
    /// Alvo do menu aberto (só existe enquanto o menu está aberto).
    menu_target: Option<MenuTarget>,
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
    draw_table(ui, state, cfg, src, widths, |ui, _| menu(ui))
}

/// Como `show`, mas o menu é montado a partir do alvo (linhas afetadas). Devolve também a ação escolhida.
pub fn show_with_menu<S: TableSource, A: Copy>(
    ui: &mut egui::Ui,
    state: &mut TableState,
    cfg: &TableConfig<'_>,
    src: &S,
    widths: &mut HashMap<String, f32>,
    menu: impl FnOnce(&MenuTarget) -> Vec<MenuEntry<A>>,
) -> (Vec<TableEvent>, Option<A>) {
    let mut chosen = None;
    let events = draw_table(ui, state, cfg, src, widths, |ui, target| chosen = entries_ui(ui, &menu(target)));
    (events, chosen)
}

fn draw_table<S: TableSource>(
    ui: &mut egui::Ui,
    state: &mut TableState,
    cfg: &TableConfig<'_>,
    src: &S,
    widths: &mut HashMap<String, f32>,
    menu: impl FnOnce(&mut egui::Ui, &MenuTarget),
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
        menu_ui(ui, state, &resp, &grid, src, hit, menu);
    }
    events
}

pub mod csv;

#[cfg(test)]
mod tests;
