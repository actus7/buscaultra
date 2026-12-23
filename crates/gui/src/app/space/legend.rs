//! Legenda do modo Espaço: uma cápsula por categoria. As que não cabem na largura viram "+N".

use buscaultra_core::space::CategoryTotal;
use buscaultra_view::format;
use eframe::egui::{self, FontId, RichText};

use super::style::{category_color, percent};
use crate::app::App;
use crate::theme;

/// Espaço entre cápsulas e largura do ponto colorido e das margens internas (px).
const GAP: f32 = 8.0;
// Margens internas, ponto e espaçamentos entre os três rótulos (calibrado nas capturas).
const CHIP_PAD: f32 = 56.0;
const NAME_SIZE: f32 = 13.0;
const DETAIL_SIZE: f32 = 11.0;
/// Reserva para a cápsula "+N" quando alguma categoria fica de fora (px).
const MORE_W: f32 = 80.0;

/// Quantas cápsulas cabem em `avail` px. Se alguma ficar de fora, deixa `reserve` px para o "+N".
pub fn fit_count(widths: &[f32], avail: f32, reserve: f32) -> usize {
    let total: f32 = widths.iter().map(|w| w + GAP).sum();
    if total <= avail {
        return widths.len();
    }
    let mut used = 0.0;
    widths
        .iter()
        .take_while(|w| {
            used += *w + GAP;
            used + reserve <= avail
        })
        .count()
}

impl App {
    pub(super) fn space_legend(&mut self, ui: &mut egui::Ui) {
        let p = theme::palette(ui.ctx());
        let dark = ui.visuals().dark_mode;
        let Some(d) = &self.space.data else { return };
        let total: u64 = d.categories.iter().map(|c| c.size).sum();
        let mut cats: Vec<&CategoryTotal> = d.categories.iter().filter(|c| c.size > 0).collect();
        cats.sort_by_key(|x| std::cmp::Reverse(x.size));
        let items: Vec<(String, String)> = cats
            .iter()
            .map(|c| {
                (
                    c.category.label().to_owned(),
                    format!("{} · {}", format::size(c.size), percent(c.size, total)),
                )
            })
            .collect();
        let widths: Vec<f32> = items.iter().map(|(n, d)| chip_width(ui, n, d)).collect();
        let shown = fit_count(&widths, ui.available_width(), MORE_W);
        let hidden = &cats[shown..];
        ui.horizontal(|ui| {
            for (c, (name, detail)) in cats.iter().zip(&items).take(shown) {
                chip(
                    ui,
                    category_color(c.category, dark),
                    name,
                    detail,
                    p.text,
                    p.text3,
                    p.surface2,
                );
            }
            if !hidden.is_empty() {
                let rest: u64 = hidden.iter().map(|c| c.size).sum();
                let detail = format!("{} · {}", format::size(rest), percent(rest, total));
                chip(
                    ui,
                    p.text3,
                    &format!("+{}", hidden.len()),
                    &detail,
                    p.text2,
                    p.text3,
                    p.surface2,
                );
            }
        });
    }
}

/// Largura de uma cápsula, medida pelo texto que ela mostra.
fn chip_width(ui: &egui::Ui, name: &str, detail: &str) -> f32 {
    let painter = ui.painter();
    let n = painter
        .layout_no_wrap(
            name.to_owned(),
            FontId::proportional(NAME_SIZE),
            egui::Color32::WHITE,
        )
        .size()
        .x;
    let d = painter
        .layout_no_wrap(
            detail.to_owned(),
            FontId::proportional(DETAIL_SIZE),
            egui::Color32::WHITE,
        )
        .size()
        .x;
    n + d + CHIP_PAD
}

/// Cápsula com ponto colorido, nome e detalhe.
fn chip(
    ui: &mut egui::Ui,
    dot: egui::Color32,
    name: &str,
    detail: &str,
    name_color: egui::Color32,
    detail_color: egui::Color32,
    fill: egui::Color32,
) {
    egui::Frame::new()
        .fill(fill)
        .corner_radius(egui::CornerRadius::same(u8::MAX))
        .inner_margin(egui::Margin::symmetric(8, 3))
        .show(ui, |ui| {
            ui.horizontal(|ui| {
                ui.label(RichText::new("●").color(dot).small());
                ui.label(RichText::new(name).color(name_color));
                ui.label(RichText::new(detail).size(DETAIL_SIZE).color(detail_color));
            });
        });
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn every_chip_shown_when_the_row_is_wide_enough() {
        assert_eq!(fit_count(&[50.0, 60.0, 70.0], 500.0, MORE_W), 3);
    }

    #[test]
    fn leftover_chips_are_counted_for_plus_n() {
        // Cada cápsula de 100 px ocupa 104 px com o gap; em 200 px cabe uma, e o "+N" (44 px) precisa de espaço.
        let widths = [100.0, 100.0, 100.0];
        let shown = fit_count(&widths, 200.0, MORE_W);
        assert_eq!(shown, 1);
        assert!(shown < widths.len());
    }

    #[test]
    fn nothing_fits_in_a_narrow_row() {
        assert_eq!(fit_count(&[100.0], 40.0, MORE_W), 0);
    }
}
