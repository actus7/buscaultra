//! Barra lateral da aba Desempenho: uma linha por dispositivo, com sparkline e valor atual.

use eframe::egui::{self, pos2, vec2, Align2, FontId, Rect, Sense, Stroke, StrokeKind};

use super::device::{self, Device, Entry};
use super::state::PerfState;
use crate::{charts, theme};

const SIDEBAR_W: f32 = 210.0;
const ROW_H: f32 = 58.0;
const SPARK_H: f32 = 22.0;
const PAD: f32 = 8.0;
const ROW_RADIUS: f32 = 6.0;

/// Desenha as linhas. Devolve o dispositivo clicado nesta passada, se houve clique.
pub fn show(ui: &mut egui::Ui, entries: &[Entry], state: &PerfState) -> Option<Device> {
    let mut clicked = None;
    ui.vertical(|ui| {
        ui.set_width(SIDEBAR_W);
        for entry in entries {
            let active = state.selected == entry.device;
            if row(ui, entry, active, state) {
                clicked = Some(entry.device);
            }
        }
    });
    clicked
}

/// Uma linha: título e valor no topo, sparkline embaixo. Devolve `true` se foi clicada.
fn row(ui: &mut egui::Ui, entry: &Entry, active: bool, state: &PerfState) -> bool {
    let p = theme::palette(ui.ctx());
    let (rect, response) = ui.allocate_exact_size(vec2(SIDEBAR_W, ROW_H), Sense::click());
    let painter = ui.painter_at(rect);
    if active {
        painter.rect_filled(rect, ROW_RADIUS, p.accent_soft);
        painter.rect_stroke(
            rect,
            ROW_RADIUS,
            Stroke::new(1.0, p.accent_line),
            StrokeKind::Inside,
        );
    } else if response.hovered() {
        painter.rect_filled(rect, ROW_RADIUS, p.hover);
    }
    let inner = rect.shrink(PAD);
    let font = FontId::proportional(13.0);
    painter.text(
        inner.left_top(),
        Align2::LEFT_TOP,
        &entry.title,
        font.clone(),
        p.text2,
    );
    painter.text(
        inner.right_top(),
        Align2::RIGHT_TOP,
        &entry.value,
        font,
        p.text,
    );
    if let Some(series) = state.series(entry.device) {
        let spark = Rect::from_min_max(
            pos2(inner.left(), inner.bottom() - SPARK_H),
            inner.right_bottom(),
        );
        let max = device::chart_max(entry.device, series);
        charts::sparkline(
            &painter,
            spark,
            &charts::Trace {
                series,
                max,
                color: p.accent,
            },
        );
    }
    response.clicked()
}
