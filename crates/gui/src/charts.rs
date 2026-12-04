//! Gráficos de séries com egui Painter (TIME UI-DESEMPENHO). Sem alocação por quadro: as linhas
//! são segmentos desenhados um a um, sem vetor de pontos intermediário.

use buscaultra_view::series::Series;
use eframe::egui::{self, pos2, Color32, Pos2, Rect, Stroke};

/// Divisões da grade horizontal (linhas nos quartos).
const GRID_DIVISIONS: usize = 4;
const LINE_WIDTH: f32 = 1.5;
const GRID_WIDTH: f32 = 1.0;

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

/// Linha do tempo de `series` dentro de `rect`, escala `0..=max`, com grade nos quartos.
/// A série ocupa a direita do gráfico e cresce para a esquerda conforme chegam amostras.
pub fn line_chart(
    painter: &egui::Painter,
    rect: Rect,
    series: &Series<f32>,
    max: f32,
    color: Color32,
    grid: Color32,
) {
    let grid_stroke = Stroke::new(GRID_WIDTH, grid);
    for k in 1..GRID_DIVISIONS {
        let y = rect.bottom() - rect.height() * k as f32 / GRID_DIVISIONS as f32;
        painter.hline(rect.x_range(), y, grid_stroke);
    }
    let slots = series.capacity();
    let first_slot = slots - series.len();
    let stroke = Stroke::new(LINE_WIDTH, color);
    let mut previous: Option<Pos2> = None;
    for (k, value) in series.iter().enumerate() {
        let point = point_at(first_slot + k, slots, value, max, rect);
        if let Some(from) = previous {
            painter.line_segment([from, point], stroke);
        }
        previous = Some(point);
    }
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
