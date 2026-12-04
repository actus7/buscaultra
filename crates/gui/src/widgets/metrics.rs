//! Cartões de métrica e cabeçalho de aba: valor atual, pico e série curta.

use eframe::egui::{self, Align, Layout, Pos2, Sense, Stroke};

use crate::app::layout::{width_class, WidthClass};
use crate::theme::{self, radius, space, tone_color, TextRole, Tone};

const CARD_H: f32 = 56.0;
const CARD_MIN_W: f32 = 120.0;
const CARD_MAX_W: f32 = 220.0;
const SPARK_W: f32 = 48.0;
/// Abaixo desta altura útil o cabeçalho mostra só o título (a lista precisa do espaço). Spec: 600 px.
const HEADER_MIN_H: f32 = 600.0;
const HEADER_CARDS_COMPACT: usize = 2;

pub struct Metric<'a> {
    pub title: &'a str,
    /// Já formatado por `crate::format` ou pelo módulo da aba.
    pub value: &'a str,
    /// Ex.: "pico 4,2 GB em 60 s".
    pub sub: Option<&'a str>,
    pub tone: Tone,
    /// Série curta, já reduzida em pontos.
    pub spark: Option<&'a [f32]>,
}

/// Cartão de altura fixa: título, valor em destaque, linha de apoio e sparkline opcional.
pub fn metric_card(ui: &mut egui::Ui, m: &Metric<'_>) -> egui::Response {
    let p = theme::palette(ui.ctx());
    let width = ui.available_width().clamp(CARD_MIN_W, CARD_MAX_W);
    let (rect, resp) = ui.allocate_exact_size(egui::vec2(width, CARD_H), Sense::hover());
    if !ui.is_rect_visible(rect) {
        return resp;
    }
    let painter = ui.painter();
    painter.rect(rect, radius::MD, p.surface2, Stroke::new(1.0, p.line), egui::StrokeKind::Inside);
    let inner = rect.shrink2(egui::vec2(space::S3, space::S2));
    let title_font = theme::text_font(TextRole::Label);
    painter.text(inner.left_top(), egui::Align2::LEFT_TOP, m.title, title_font, p.text3);
    let value_pos = egui::pos2(inner.left(), inner.bottom() - 22.0);
    painter.text(value_pos, egui::Align2::LEFT_TOP, m.value, theme::text_font(TextRole::Metric), tone_color(&p, m.tone));
    if let Some(sub) = m.sub {
        let sub_pos = egui::pos2(inner.left(), inner.bottom() - 2.0);
        painter.text(sub_pos, egui::Align2::LEFT_BOTTOM, sub, theme::text_font(TextRole::Label), p.text3);
    }
    if let Some(series) = m.spark {
        let area = egui::Rect::from_min_max(egui::pos2(inner.right() - SPARK_W, inner.top() + 14.0), inner.right_bottom());
        sparkline(painter, area, series, tone_color(&p, m.tone));
    }
    resp
}

/// Linha de pontos normalizada entre o mínimo e o máximo da série.
fn sparkline(painter: &egui::Painter, area: egui::Rect, series: &[f32], color: egui::Color32) {
    let points = spark_points(series, area);
    if points.len() >= 2 {
        painter.add(egui::Shape::line(points, Stroke::new(1.5, color)));
    }
}

/// Pontos da série dentro de `area` (vazio se houver menos de 2 valores finitos).
fn spark_points(series: &[f32], area: egui::Rect) -> Vec<Pos2> {
    let finite: Vec<f32> = series.iter().copied().filter(|v| v.is_finite()).collect();
    if finite.len() < 2 {
        return Vec::new();
    }
    let lo = finite.iter().copied().fold(f32::INFINITY, f32::min);
    let hi = finite.iter().copied().fold(f32::NEG_INFINITY, f32::max);
    let span = (hi - lo).max(f32::EPSILON);
    let step = area.width() / (finite.len() - 1) as f32;
    finite
        .iter()
        .enumerate()
        .map(|(i, v)| egui::pos2(area.left() + step * i as f32, area.bottom() - area.height() * (v - lo) / span))
        .collect()
}

/// Título da aba, contagem e até 4 cartões (2 na largura compacta). Abaixo de HEADER_MIN_H de altura útil, só o título.
pub fn page_header(ui: &mut egui::Ui, title: &str, subtitle: &str, metrics: &[Metric<'_>]) {
    let p = theme::palette(ui.ctx());
    if ui.available_height() < HEADER_MIN_H {
        return;
    }
    let max_cards = match width_class(ui.available_width()) {
        WidthClass::Compact => HEADER_CARDS_COMPACT,
        WidthClass::Regular | WidthClass::Wide => 4,
    };
    ui.horizontal(|ui| {
        ui.vertical(|ui| {
            ui.label(egui::RichText::new(title).font(theme::text_font(TextRole::Title)).color(p.text));
            ui.label(egui::RichText::new(subtitle).font(theme::text_font(TextRole::Label)).color(p.text3));
        });
        ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
            for m in metrics.iter().take(max_cards).rev() {
                metric_card(ui, m);
            }
        });
    });
}
