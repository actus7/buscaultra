//! Gráfico de uma métrica do histórico: área por bucket, lacunas e cursor. Desenhado com o painter.

use buscaultra_sys::history::Bucket;
use buscaultra_view::history::slot_at;
use eframe::egui::{self, pos2, vec2, Color32, Pos2, Rect, Sense, Stroke};

use crate::{charts, theme};

const LANE_H: f32 = 84.0;
const RADIUS: f32 = 8.0;
const LINE_W: f32 = 1.5;
const CURSOR_W: f32 = 1.0;
const FILL_ALPHA: f32 = 0.18;
const SELECTION_ALPHA: f32 = 0.12;

/// Uma linha do histórico: série já em buckets, escala e formatação do valor.
pub struct Lane<'a> {
    pub title: &'a str,
    pub series: &'a [Option<Bucket>],
    /// Valor que chega ao topo do gráfico.
    pub max: f32,
    pub color: Color32,
    pub format: fn(f32) -> String,
}

/// Desenha o gráfico e devolve a resposta do ponteiro (clique e arrasto).
/// `cursor` e `selected` são índices de bucket.
pub fn show(
    ui: &mut egui::Ui,
    lane: &Lane<'_>,
    cursor: Option<usize>,
    selected: Option<(usize, usize)>,
) -> egui::Response {
    let p = theme::palette(ui.ctx());
    ui.label(egui::RichText::new(header(lane, cursor)).color(p.text2));
    let (rect, response) =
        ui.allocate_exact_size(vec2(ui.available_width(), LANE_H), Sense::click_and_drag());
    let painter = ui.painter_at(rect);
    painter.rect_filled(rect, RADIUS, p.surface2);
    let count = lane.series.len();
    if let Some((lo, hi)) = selected.filter(|_| count > 0) {
        let left = x_of(rect, lo, count);
        let right = x_of(rect, hi, count);
        let band = Rect::from_min_max(
            pos2(left, rect.top()),
            pos2(right.max(left + 1.0), rect.bottom()),
        );
        painter.rect_filled(band, 0.0, p.accent.gamma_multiply(SELECTION_ALPHA));
    }
    draw_curve(&painter, rect, lane);
    if let Some(i) = cursor.filter(|_| count > 0) {
        let x = x_of(rect, i, count);
        painter.vline(x, rect.y_range(), Stroke::new(CURSOR_W, p.text2));
    }
    response
}

/// Slot sob o ponteiro, se ele estiver sobre o gráfico (ou arrastando a partir dele).
pub fn pointer_slot(response: &egui::Response, count: usize) -> Option<usize> {
    let pos = response
        .interact_pointer_pos()
        .or_else(|| response.hover_pos())?;
    Some(slot_at(
        response.rect.left(),
        response.rect.width(),
        pos.x,
        count,
    ))
}

/// Título, valor no cursor e máximo do bucket.
fn header(lane: &Lane<'_>, cursor: Option<usize>) -> String {
    match cursor {
        None => format!("{} · passe o ponteiro para ver", lane.title),
        Some(i) => match lane.series.get(i).copied().flatten() {
            Some(b) => format!(
                "{} · {} (máx. {})",
                lane.title,
                (lane.format)(b.avg),
                (lane.format)(b.max)
            ),
            None => format!("{} · sem leitura neste momento", lane.title),
        },
    }
}

fn x_of(rect: Rect, slot: usize, count: usize) -> f32 {
    charts::point_at(slot, count, 0.0, 1.0, rect).x
}

/// Área e linha de cada bucket. Lacuna (`None`) interrompe a linha e a área.
fn draw_curve(painter: &egui::Painter, rect: Rect, lane: &Lane<'_>) {
    let fill = lane.color.gamma_multiply(FILL_ALPHA);
    let stroke = Stroke::new(LINE_W, lane.color);
    let count = lane.series.len();
    let mut previous: Option<Pos2> = None;
    for (i, bucket) in lane.series.iter().enumerate() {
        let point = bucket.map(|b| charts::point_at(i, count, b.avg, lane.max, rect));
        if let (Some(from), Some(to)) = (previous, point) {
            let quad = vec![
                from,
                to,
                pos2(to.x, rect.bottom()),
                pos2(from.x, rect.bottom()),
            ];
            painter.add(egui::Shape::convex_polygon(quad, fill, Stroke::NONE));
            painter.line_segment([from, to], stroke);
        }
        previous = point;
    }
}
