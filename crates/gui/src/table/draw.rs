//! Pintura da tabela: cabeçalho, listras, seleção, ícones e texto das células.

use super::*;

pub(super) fn header_ui(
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
        let resp = ui.interact(cell, ui.make_persistent_id(("tabela-th", cfg.id, col.key)), Sense::click())
            .on_hover_text("Clique para ordenar: crescente → decrescente → sem ordem. Várias colunas se combinam.");
        let sorted = cfg.sort.get(col.key);
        let color = if sorted.is_some() || resp.hovered() { p.text2 } else { p.text3 };
        let align_right = col.numeric;
        let mut job = simple_job(col.title, font.clone(), color);
        if let Some((rank, desc)) = sorted {
            let chevron = if desc { theme::icon::CHEVRON } else { theme::icon::CHEVRON_UP };
            job.append(&format!("  {chevron}"), 0.0, TextFormat { font_id: theme::icon_font(CHEVRON_SIZE), color: p.accent, valign: Align::Center, ..Default::default() });
            // Com mais de uma coluna, o número diz a prioridade (1 manda, 2 desempata...).
            if cfg.sort.keys().len() > 1 {
                job.append(&(rank + 1).to_string(), 2.0, TextFormat { font_id: FontId::proportional(RANK_SIZE), color: p.accent, valign: Align::Center, ..Default::default() });
            }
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


pub(super) fn paint_rows<S: TableSource>(painter: &Painter, p: &Palette, g: &Grid<'_>, src: &S, focused: bool, hover: Option<Pos2>) {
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

pub(super) fn paint_cells<S: TableSource>(painter: &Painter, p: &Palette, g: &Grid<'_>, src: &S, rect: Rect, i: usize) {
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

pub(super) fn lead_width(lead: &Lead) -> f32 {
    match lead {
        Lead::Tree { .. } => TREE_W,
        Lead::Image(..) | Lead::Glyph(..) => LEAD_W,
    }
}

pub(super) fn draw_lead(painter: &Painter, span: Rect, lead: &Lead) {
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

pub(super) fn draw_image(painter: &Painter, center: Pos2, tex: egui::TextureId, tint: Color32) {
    let uv = Rect::from_min_max(egui::pos2(0.0, 0.0), egui::pos2(1.0, 1.0));
    painter.image(tex, Rect::from_center_size(center, egui::vec2(LEAD_SIZE, LEAD_SIZE)), uv, tint);
}

/// Texto simples de uma linha, sem quebra.
pub fn simple_job(text: &str, font: FontId, color: Color32) -> LayoutJob {
    LayoutJob::simple_singleline(text.to_owned(), font, color)
}

/// Texto em uma linha, cortado com "…" e centralizado na vertical.
pub(super) fn cell_text(painter: &Painter, cell: Rect, mut job: LayoutJob, right: bool) {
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

