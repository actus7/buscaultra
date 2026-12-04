//! Destaques no topo da árvore lateral: as maiores pastas da pasta em foco e os maiores arquivos.
//! Lê o resumo já calculado na chegada da resposta, sem trabalho por quadro.

use buscaultra_view::format;
use eframe::egui::{self, RichText};

use super::summary::{Highlight, Summary};
use super::tree::TreeAction;
use super::App;
use crate::theme;

impl App {
    /// Desenha as duas listas e devolve a ação do clique, se houve.
    pub(super) fn space_highlights(&mut self, ui: &mut egui::Ui) -> Option<TreeAction> {
        let summary = std::mem::take(&mut self.space.summary);
        let action = highlights_ui(ui, &summary);
        self.space.summary = summary;
        action
    }
}

fn highlights_ui(ui: &mut egui::Ui, summary: &Summary) -> Option<TreeAction> {
    let p = theme::palette(ui.ctx());
    let mut action = None;
    for (title, items, folder) in [
        ("Maiores pastas", &summary.folders, true),
        ("Maiores arquivos", &summary.files, false),
    ] {
        if items.is_empty() {
            continue;
        }
        ui.label(
            RichText::new(title)
                .font(theme::semibold(12.5))
                .color(p.text2),
        );
        for item in items {
            if highlight_row(ui, item, folder) {
                action = Some(if folder {
                    TreeAction::Open(item.path.clone())
                } else {
                    TreeAction::Select(item.path.clone())
                });
            }
        }
        ui.add_space(6.0);
    }
    action
}

/// Uma linha clicável: nome (cortado com reticências) e tamanho. Devolve `true` no clique.
fn highlight_row(ui: &mut egui::Ui, item: &Highlight, folder: bool) -> bool {
    let p = theme::palette(ui.ctx());
    let size = format::size(item.size);
    let resp = ui
        .horizontal(|ui| {
            let glyph = if folder { theme::icon::FOLDER } else { "" };
            let name = if glyph.is_empty() {
                item.name.clone()
            } else {
                format!("{glyph} {}", item.name)
            };
            ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                ui.label(RichText::new(&size).small().color(p.text3));
                ui.with_layout(egui::Layout::left_to_right(egui::Align::Center), |ui| {
                    ui.add(egui::Label::new(RichText::new(name).color(p.text)).truncate());
                });
            });
        })
        .response
        .interact(egui::Sense::click());
    resp.on_hover_text(item.path.clone()).clicked()
}
