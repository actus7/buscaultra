//! Gráficos de séries com egui Painter (TIME UI-DESEMPENHO). Sem alocação por quadro: as linhas
//! são segmentos desenhados um a um, sem vetor de pontos intermediário.

use buscaultra_view::series::Series;
use eframe::egui::{self, pos2, Color32, Pos2, Rect, Stroke};

/// Divisões da grade horizontal (linhas nos quartos).
const GRID_DIVISIONS: usize = 4;
const LINE_WIDTH: f32 = 1.5;
const GRID_WIDTH: f32 = 1.0;
/// Opacidade da área sob a curva (fração da cor da série).
const AREA_ALPHA: f32 = 0.18;
const LABEL_SIZE: f32 = 10.5;

/// Fração de `value` em `0..=max`, limitada a `0..=1`. Valor não finito ou `max` não positivo dá 0.
pub fn unit(value: f32, max: f32) -> f32 {
    if !value.is_finite() || max <= 0.0 {
        return 0.0;
    }
    (value / max).clamp(0.0, 1.0)
}

/// Ponto do `slot` (de `slots` posições, da esquerda para a direita) para `value` na escala `0..=max`.
/// O último slot fica na borda direita e o valor máximo na borda superior.
pub fn point_at(slot: usize, slots: usize, value: f32, max: f32, rect: Rect) -> Pos2 {
    let step = if slots > 1 {
        rect.width() / (slots - 1) as f32
    } else {
        0.0
    };
    let x = rect.left() + slot as f32 * step;
    let y = rect.bottom() - unit(value, max) * rect.height();
    pos2(x, y)
}

/// Maior valor da série, nunca abaixo de `floor` (escala de gráficos sem limite fixo, como a rede).
pub fn peak(series: &Series<f32>, floor: f32) -> f32 {
    series.iter().fold(floor, f32::max)
}

/// Série com escala: o que o gráfico precisa para desenhar uma curva.
pub struct Trace<'a> {
    pub series: &'a Series<f32>,
    /// Valor que chega ao topo do gráfico.
    pub max: f32,
    pub color: Color32,
}

/// Cores e rótulos do gráfico grande: grade, texto e o valor do topo ("100%", por exemplo).
pub struct Axis<'a> {
    pub grid: Color32,
    pub text: Color32,
    pub top: &'a str,
}

/// Curva da série. Amostra `NaN` (lacuna, aba fora de foco) interrompe a linha.
/// A série ocupa a direita do gráfico e cresce para a esquerda conforme chegam amostras.
fn trace_points<'a>(rect: Rect, trace: &'a Trace<'_>) -> impl Iterator<Item = Option<Pos2>> + 'a {
    let slots = trace.series.capacity();
    let first_slot = slots - trace.series.len();
    trace
        .series
        .iter()
        .enumerate()
        .map(move |(k, value)| (!value.is_nan()).then(|| point_at(first_slot + k, slots, value, trace.max, rect)))
}

/// Só a linha, sem grade nem área: para as sparklines da barra lateral.
pub fn sparkline(painter: &egui::Painter, rect: Rect, trace: &Trace<'_>) {
    let stroke = Stroke::new(LINE_WIDTH, trace.color);
    let mut previous: Option<Pos2> = None;
    for point in trace_points(rect, trace) {
        if let (Some(from), Some(to)) = (previous, point) {
            painter.line_segment([from, to], stroke);
        }
        previous = point;
    }
}

/// Gráfico grande: área translúcida sob a linha, grade nos quartos e rótulos discretos
/// (topo, "0" embaixo e "60 segundos" à direita).
pub fn area_chart(painter: &egui::Painter, rect: Rect, trace: &Trace<'_>, axis: &Axis<'_>) {
    let grid_stroke = Stroke::new(GRID_WIDTH, axis.grid);
    for k in 1..GRID_DIVISIONS {
        let y = rect.bottom() - rect.height() * k as f32 / GRID_DIVISIONS as f32;
        painter.hline(rect.x_range(), y, grid_stroke);
    }
    let fill = trace.color.gamma_multiply(AREA_ALPHA);
    let stroke = Stroke::new(LINE_WIDTH, trace.color);
    let mut previous: Option<Pos2> = None;
    for point in trace_points(rect, trace) {
        if let (Some(from), Some(to)) = (previous, point) {
            let base = rect.bottom();
            let quad = vec![from, to, pos2(to.x, base), pos2(from.x, base)];
            painter.add(egui::Shape::convex_polygon(quad, fill, Stroke::NONE));
            painter.line_segment([from, to], stroke);
        }
        previous = point;
    }
    label(painter, rect.left_top(), egui::Align2::LEFT_TOP, axis.top, axis.text);
    label(painter, rect.left_bottom(), egui::Align2::LEFT_BOTTOM, "0", axis.text);
    label(painter, rect.right_bottom(), egui::Align2::RIGHT_BOTTOM, "60 segundos", axis.text);
}

fn label(painter: &egui::Painter, at: Pos2, align: egui::Align2, text: &str, color: Color32) {
    painter.text(at, align, text, egui::FontId::proportional(LABEL_SIZE), color);
}

/// Barra horizontal de uso: trilho e preenchimento proporcional a `fraction` (0..=1).
pub fn usage_bar(
    painter: &egui::Painter,
    rect: Rect,
    fraction: f32,
    fill: Color32,
    track: Color32,
) {
    painter.rect_filled(rect, rect.height() / 2.0, track);
    let filled = Rect::from_min_size(
        rect.min,
        egui::vec2(rect.width() * unit(fraction, 1.0), rect.height()),
    );
    painter.rect_filled(filled, rect.height() / 2.0, fill);
}

#[cfg(test)]
mod tests {
    use super::*;
    use eframe::egui::{pos2, Rect};

    fn plot() -> Rect {
        Rect::from_min_max(pos2(0.0, 0.0), pos2(100.0, 50.0))
    }

    #[test]
    fn last_slot_sits_on_the_right_edge() {
        let point = point_at(59, 60, 0.0, 100.0, plot());
        assert_eq!(point.x, 100.0);
    }

    #[test]
    fn max_value_sits_on_the_top_edge_and_zero_on_the_bottom() {
        assert_eq!(point_at(0, 60, 100.0, 100.0, plot()).y, 0.0);
        assert_eq!(point_at(0, 60, 0.0, 100.0, plot()).y, 50.0);
    }

    #[test]
    fn values_above_max_are_clipped_to_the_top() {
        assert_eq!(point_at(0, 60, 250.0, 100.0, plot()).y, 0.0);
    }

    #[test]
    fn non_finite_value_is_drawn_at_zero() {
        assert_eq!(unit(f32::NAN, 100.0), 0.0);
        assert_eq!(unit(f32::INFINITY, 100.0), 0.0);
    }

    #[test]
    fn non_positive_max_gives_zero_fraction() {
        assert_eq!(unit(50.0, 0.0), 0.0);
        assert_eq!(unit(50.0, -1.0), 0.0);
    }

    #[test]
    fn peak_never_goes_below_the_floor() {
        let mut series = Series::new(4);
        assert_eq!(peak(&series, 1024.0), 1024.0);
        series.push(10.0);
        series.push(4096.0);
        assert_eq!(peak(&series, 1024.0), 4096.0);
    }
}
