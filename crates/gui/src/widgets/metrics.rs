//! Cartões de métrica e cabeçalho de aba: valor atual, pico e série curta.

use eframe::egui::{self, Align, Layout, Pos2, Sense, Stroke};

use crate::app::layout::{width_class, WidthClass};
use crate::theme::{self, radius, space, tone_color, TextRole, Tone};

/// Título (11 pt) + valor (20 pt) + legenda (11 pt) empilhados mais as margens internas.
const CARD_H: f32 = 68.0;
const CARD_MIN_W: f32 = 120.0;
const CARD_MAX_W: f32 = 220.0;
const SPARK_W: f32 = 48.0;
const SPARK_GAP: f32 = 6.0;
/// Altura útil mínima para os cartões. Abaixo disso o cabeçalho vira uma linha de texto com as
/// mesmas métricas (nunca some). Medida em 900x600 e 1180x740: a altura útil fica acima deste valor.
const HEADER_CARDS_MIN_H: f32 = 320.0;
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

/// Uma linha de texto do cartão: conteúdo, fonte e cor.
struct CardLine<'a> {
    text: &'a str,
    font: egui::FontId,
    color: egui::Color32,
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
    // Com sparkline, o texto usa só a faixa à esquerda dela: nada invade o desenho.
    let text_area = match m.spark {
        Some(_) => egui::Rect::from_min_max(inner.min, egui::pos2(inner.right() - SPARK_W - SPARK_GAP, inner.bottom())),
        None => inner,
    };
    let tone = tone_color(&p, m.tone);
    let lines = [
        Some(CardLine { text: m.title, font: theme::text_font(TextRole::Label), color: p.text3 }),
        Some(CardLine { text: m.value, font: theme::text_font(TextRole::Metric), color: tone }),
        m.sub.map(|sub| CardLine { text: sub, font: theme::text_font(TextRole::Label), color: p.text3 }),
    ];
    stack_lines(painter, text_area, lines.into_iter().flatten());
    if let Some(series) = m.spark {
        let area = egui::Rect::from_min_max(egui::pos2(inner.right() - SPARK_W, inner.top() + 14.0), inner.right_bottom());
        sparkline(painter, area, series, tone);
    }
    resp
}

/// Empilha as linhas de cima para baixo, cada uma na altura real da sua fonte, truncada com
/// reticências na largura da área. Assim o valor nunca cobre o título nem a legenda.
fn stack_lines<'a>(painter: &egui::Painter, area: egui::Rect, lines: impl Iterator<Item = CardLine<'a>>) {
    let mut y = area.top();
    for line in lines {
        let mut job = egui::text::LayoutJob::simple_singleline(line.text.to_owned(), line.font, line.color);
        job.wrap.max_width = area.width();
        job.wrap.overflow_character = Some('…');
        let galley = painter.layout_job(job);
        let h = galley.size().y;
        painter.galley(egui::pos2(area.left(), y), galley, line.color);
        y += h;
    }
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

/// Como o cabeçalho aparece: cartões, ou uma linha de texto quando a altura é pequena.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum HeaderMode {
    Cards,
    Compact,
}

/// Decisão pura pela altura útil disponível.
pub fn header_mode(available_h: f32) -> HeaderMode {
    if available_h >= HEADER_CARDS_MIN_H {
        HeaderMode::Cards
    } else {
        HeaderMode::Compact
    }
}

/// Linha de texto do cabeçalho compacto: "Serviços · 326 serviços · Em execução 12 · Parados 40".
pub fn compact_line(title: &str, subtitle: &str, metrics: &[Metric<'_>]) -> String {
    let mut parts = vec![title.to_owned()];
    if !subtitle.is_empty() {
        parts.push(subtitle.to_owned());
    }
    parts.extend(metrics.iter().map(|m| format!("{} {}", m.title, m.value)));
    parts.join(" · ")
}

/// Título da aba, contagem e até 4 cartões (2 na largura compacta). Com pouca altura, uma linha de texto.
pub fn page_header(ui: &mut egui::Ui, title: &str, subtitle: &str, metrics: &[Metric<'_>]) {
    if header_mode(ui.available_height()) == HeaderMode::Compact {
        let line = compact_line(title, subtitle, metrics);
        let color = theme::palette(ui.ctx()).text2;
        ui.add(egui::Label::new(egui::RichText::new(line).font(theme::text_font(TextRole::Label)).color(color)).truncate());
        return;
    }
    let p = theme::palette(ui.ctx());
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

#[cfg(test)]
mod header_tests {
    use super::*;

    #[test]
    fn cards_show_from_900x600_and_up_and_text_line_below() {
        assert_eq!(header_mode(450.0), HeaderMode::Cards);
        assert_eq!(header_mode(HEADER_CARDS_MIN_H), HeaderMode::Cards);
        assert_eq!(header_mode(HEADER_CARDS_MIN_H - 0.5), HeaderMode::Compact);
        assert_eq!(header_mode(120.0), HeaderMode::Compact);
    }

    #[test]
    fn compact_line_joins_title_subtitle_and_metrics() {
        let running = "3".to_owned();
        let metrics = [Metric { title: "Em execução", value: &running, sub: None, tone: Tone::Success, spark: None }];
        assert_eq!(compact_line("Serviços", "12 serviços", &metrics), "Serviços · 12 serviços · Em execução 3");
        assert_eq!(compact_line("Serviços", "", &[]), "Serviços");
    }
}
