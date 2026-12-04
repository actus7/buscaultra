//! Gráfico de uma métrica do histórico: área por bucket, lacunas e cursor. Desenhado com o painter.
//!
//! Tudo que tem posição horizontal usa o mesmo mapeamento tempo→x: o início do intervalo na
//! borda esquerda e "agora" (`to_unix`) na borda direita, sem importar quantos buckets têm dados.

use buscaultra_sys::history::{Bucket, Range};
use buscaultra_view::history::{bucket_start, slot_of};
use eframe::egui::{self, pos2, vec2, Color32, Pos2, Rect, Sense, Stroke};

use crate::{charts, theme};

const LANE_H: f32 = 84.0;
const RADIUS: f32 = 8.0;
const LINE_W: f32 = 1.5;
const CURSOR_W: f32 = 1.0;
const FILL_ALPHA: f32 = 0.18;
const SELECTION_ALPHA: f32 = 0.12;

/// Uma linha do histórico: série já em buckets, intervalo, escala e formatação do valor.
pub struct Lane<'a> {
    pub title: &'a str,
    pub series: &'a [Option<Bucket>],
    /// Intervalo que o gráfico inteiro mostra (a série cobre exatamente este intervalo).
    pub range: Range,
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
        let left = edge_x(rect, lane.range, count, lo);
        let right = edge_x(rect, lane.range, count, hi + 1);
        let band = Rect::from_min_max(
            pos2(left, rect.top()),
            pos2(right.max(left + 1.0), rect.bottom()),
        );
        painter.rect_filled(band, 0.0, p.accent.gamma_multiply(SELECTION_ALPHA));
    }
    draw_curve(&painter, rect, lane);
    if let Some(i) = cursor.filter(|_| count > 0) {
        let x = slot_x(rect, lane.range, count, i);
        painter.vline(x, rect.y_range(), Stroke::new(CURSOR_W, p.text2));
    }
    response
}

/// Bucket sob o ponteiro, se ele estiver sobre o gráfico (ou arrastando a partir dele).
pub fn pointer_slot(response: &egui::Response, range: Range, count: usize) -> Option<usize> {
    let pos = response
        .interact_pointer_pos()
        .or_else(|| response.hover_pos())?;
    Some(slot_at_x(
        range,
        count,
        response.rect.left(),
        response.rect.width(),
        pos.x,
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

/// Posição x de um instante num gráfico que vai de `left` por `width`: `from_unix` na borda
/// esquerda, `to_unix` (agora) na direita. Fora do intervalo, para na borda.
fn time_x(range: Range, unix: f64, left: f32, width: f32) -> f32 {
    let span = (range.to_unix - range.from_unix) as f64;
    if span <= 0.0 {
        return left;
    }
    let t = ((unix - range.from_unix as f64) / span).clamp(0.0, 1.0);
    left + (t * f64::from(width)) as f32
}

/// Instante do meio do bucket `slot` de `count`: onde o ponto da série é desenhado.
fn slot_mid(range: Range, count: usize, slot: usize) -> f64 {
    let span = (range.to_unix - range.from_unix) as f64;
    range.from_unix as f64 + (slot as f64 + 0.5) * span / count.max(1) as f64
}

/// Bucket sob a coordenada `x`: o inverso de `time_x`, pelo mesmo corte que a consulta usa.
fn slot_at_x(range: Range, count: usize, left: f32, width: f32, x: f32) -> usize {
    let t = if width > 0.0 {
        f64::from((x - left) / width).clamp(0.0, 1.0)
    } else {
        0.0
    };
    let unix = range.from_unix + (t * (range.to_unix - range.from_unix) as f64) as i64;
    slot_of(range, unix, count)
}

/// x do meio do bucket `slot`.
fn slot_x(rect: Rect, range: Range, count: usize, slot: usize) -> f32 {
    time_x(range, slot_mid(range, count, slot), rect.left(), rect.width())
}

/// x da borda que começa o bucket `slot` (`count` é a borda de "agora").
fn edge_x(rect: Rect, range: Range, count: usize, slot: usize) -> f32 {
    let at = bucket_start(range, count, slot) as f64;
    time_x(range, at, rect.left(), rect.width())
}

/// Área e linha de cada bucket. Lacuna (`None`) interrompe a linha e a área.
fn draw_curve(painter: &egui::Painter, rect: Rect, lane: &Lane<'_>) {
    let fill = lane.color.gamma_multiply(FILL_ALPHA);
    let stroke = Stroke::new(LINE_W, lane.color);
    let count = lane.series.len();
    let mut previous: Option<Pos2> = None;
    for (i, bucket) in lane.series.iter().enumerate() {
        let point = bucket.map(|b| {
            let y = rect.bottom() - charts::unit(b.avg, lane.max) * rect.height();
            pos2(slot_x(rect, lane.range, count, i), y)
        });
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

#[cfg(test)]
mod tests {
    use super::*;

    const DAY: i64 = 86_400;
    const WIDTH: f32 = 1140.0;

    fn day() -> Range {
        Range { from_unix: 1_000_000, to_unix: 1_000_000 + DAY }
    }

    fn week() -> Range {
        Range { from_unix: 1_000_000, to_unix: 1_000_000 + 7 * DAY }
    }

    #[test]
    fn interval_start_is_left_edge_and_now_is_right_edge() {
        assert_eq!(time_x(day(), 1_000_000.0, 0.0, WIDTH), 0.0);
        assert_eq!(time_x(day(), (1_000_000 + DAY) as f64, 0.0, WIDTH), WIDTH);
    }

    #[test]
    fn sparse_point_lands_at_its_share_of_the_interval() {
        let at = (1_000_000 + DAY * 3 / 4) as f64;
        assert!((time_x(day(), at, 0.0, WIDTH) - WIDTH * 0.75).abs() < 0.01);
    }

    #[test]
    fn last_bucket_sits_half_a_bucket_before_now() {
        let count = 480;
        let half_bucket = WIDTH / count as f32 / 2.0;
        let x = slot_x(Rect::from_min_size(pos2(0.0, 0.0), vec2(WIDTH, 10.0)), day(), count, count - 1);
        assert!((WIDTH - x - half_bucket).abs() < 0.01, "x = {x}");
    }

    #[test]
    fn pointer_on_a_bucket_reads_back_the_same_bucket_for_24h_and_7d() {
        for range in [day(), week()] {
            let count = 480;
            for slot in 0..count {
                let x = time_x(range, slot_mid(range, count, slot), 0.0, WIDTH);
                assert_eq!(slot_at_x(range, count, 0.0, WIDTH, x), slot, "bucket {slot}");
            }
        }
    }

    #[test]
    fn pointer_at_the_edges_reads_first_and_last_bucket() {
        assert_eq!(slot_at_x(day(), 480, 0.0, WIDTH, 0.0), 0);
        assert_eq!(slot_at_x(day(), 480, 0.0, WIDTH, WIDTH), 479);
    }

    #[test]
    fn zero_width_or_zero_span_does_not_divide_by_zero() {
        assert_eq!(slot_at_x(day(), 480, 0.0, 0.0, 50.0), 0);
        let empty = Range { from_unix: 5, to_unix: 5 };
        assert_eq!(time_x(empty, 5.0, 7.0, WIDTH), 7.0);
    }
}
