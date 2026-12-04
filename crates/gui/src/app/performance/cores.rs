//! Grade de núcleos lógicos da CPU, com rótulo P/E em processadores híbridos.

use buscaultra_sys::hardware::cpu::CoreKind;
use buscaultra_sys::snapshot::Snapshot;
use eframe::egui::{self, pos2, vec2, Align2, FontId, Rect, Sense};

use super::fmt;
use crate::{charts, theme};

const TILE_W: f32 = 84.0;
const TILE_H: f32 = 36.0;
const TILE_PAD: f32 = 6.0;
const TILE_RADIUS: f32 = 6.0;
const BAR_H: f32 = 4.0;

/// `P` para núcleo de desempenho, `E` para eficiência (incluindo a de baixo consumo), vazio se não houver.
pub fn kind_label(kind: Option<&CoreKind>) -> &'static str {
    match kind {
        Some(CoreKind::Performance) => "P",
        Some(CoreKind::Efficiency | CoreKind::LowPowerEfficiency) => "E",
        Some(CoreKind::Standard) | None => "",
    }
}

/// Grade de um bloco por núcleo lógico. Não desenha nada se ainda não há medição por núcleo.
pub fn show(ui: &mut egui::Ui, snap: &Snapshot, kinds: &[CoreKind]) {
    let p = theme::palette(ui.ctx());
    if snap.cpu.per_core_percent.is_empty() {
        return;
    }
    ui.label(egui::RichText::new("Núcleos lógicos").color(p.text2));
    ui.horizontal_wrapped(|ui| {
        ui.spacing_mut().item_spacing = vec2(6.0, 6.0);
        for (index, percent) in snap.cpu.per_core_percent.iter().enumerate() {
            tile(ui, index, *percent, kinds.get(index));
        }
    });
}

/// Um núcleo: rótulo e porcentagem, com barra de uso embaixo.
fn tile(ui: &mut egui::Ui, index: usize, percent: f32, kind: Option<&CoreKind>) {
    let p = theme::palette(ui.ctx());
    let (rect, _) = ui.allocate_exact_size(vec2(TILE_W, TILE_H), Sense::hover());
    let painter = ui.painter_at(rect);
    painter.rect_filled(rect, TILE_RADIUS, p.surface2);
    let inner = rect.shrink(TILE_PAD);
    let tag = kind_label(kind);
    let label = if tag.is_empty() {
        index.to_string()
    } else {
        format!("{index} {tag}")
    };
    let font = FontId::proportional(12.0);
    painter.text(
        inner.left_top(),
        Align2::LEFT_TOP,
        label,
        font.clone(),
        p.text2,
    );
    painter.text(
        inner.right_top(),
        Align2::RIGHT_TOP,
        fmt::percent(percent),
        font,
        p.text,
    );
    let bar = Rect::from_min_max(
        pos2(inner.left(), inner.bottom() - BAR_H),
        inner.right_bottom(),
    );
    charts::usage_bar(&painter, bar, percent / 100.0, p.accent, p.line);
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn hybrid_cores_are_labelled_p_and_e() {
        assert_eq!(kind_label(Some(&CoreKind::Performance)), "P");
        assert_eq!(kind_label(Some(&CoreKind::Efficiency)), "E");
        assert_eq!(kind_label(Some(&CoreKind::LowPowerEfficiency)), "E");
    }

    #[test]
    fn homogeneous_cores_have_no_label() {
        assert_eq!(kind_label(Some(&CoreKind::Standard)), "");
        assert_eq!(kind_label(None), "");
    }
}
