//! Aba Desempenho: CPU e memória ao vivo, lidas da thread de amostragem.

use buscaultra_sys::sampler::Cadence;
use eframe::egui::{self, RichText, Stroke};

use super::App;
use buscaultra_view::format;
use crate::prefs::Tab;
use crate::theme;

const CARD_W: f32 = 220.0;

impl App {
    /// Coleta só com a aba Desempenho visível; nas demais a thread fica pausada.
    /// Chamada a cada quadro (o envio só acontece quando a cadência muda).
    pub(super) fn sync_sampler(&self, ctx: &egui::Context) {
        let minimized = ctx.input(|i| i.viewport().minimized.unwrap_or(false));
        let cadence = match (self.visible && !minimized, self.prefs.tab) {
            (true, Tab::Desempenho) => Cadence::Foreground,
            (true, Tab::Processos) => Cadence::Processes,
            _ => Cadence::Paused,
        };
        self.sampler.set_cadence(cadence);
    }

    pub(super) fn performance_view(&self, ui: &mut egui::Ui) {
        let p = theme::palette(ui.ctx());
        let Some(snap) = self.sampler.latest() else {
            ui.label(RichText::new("Coletando dados…").color(p.text2));
            return;
        };
        let used = snap.memory.total_bytes.saturating_sub(snap.memory.available_bytes);
        ui.horizontal_wrapped(|ui| {
            stat_card(ui, "Processador", &format!("{:.0}%", snap.cpu.total_percent), "uso total");
            stat_card(
                ui,
                "Memória",
                &format!("{}%", snap.memory.load_percent),
                &format!("{} em uso de {}", format::size(used), format::size(snap.memory.total_bytes)),
            );
        });
    }
}

/// Cartão com título, valor grande e detalhe.
fn stat_card(ui: &mut egui::Ui, title: &str, value: &str, detail: &str) {
    let p = theme::palette(ui.ctx());
    egui::Frame::new()
        .fill(p.surface2)
        .stroke(Stroke::new(1.0, p.line))
        .corner_radius(10)
        .inner_margin(egui::Margin::same(14))
        .show(ui, |ui| {
            ui.set_width(CARD_W);
            ui.label(RichText::new(title).color(p.text2));
            ui.label(RichText::new(value).font(theme::semibold(28.0)).color(p.text));
            ui.label(RichText::new(detail).color(p.text3));
        });
}
