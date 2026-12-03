//! Barra de status: contagem à esquerda; à direita, a atividade do serviço
//! (indexação, conteúdo) num item discreto que abre os detalhes.

use buscaultra_core::protocol::{ContentStatus, StatusResponse, VolumeState};
use eframe::egui::{self, Align, Layout, RichText};

use super::{settings, App, Empty};
use crate::{format, theme};

const PROGRESS_W: f32 = 56.0;

/// Porcentagem do conteúdo já indexado (0–100).
fn content_percent(c: &ContentStatus) -> u8 {
    let total = c.indexed + c.pending;
    if total == 0 {
        return 100;
    }
    (c.indexed.saturating_mul(100) / total).min(100) as u8
}

/// O que o item de atividade mostra (um estado por vez, do mais importante).
enum Activity {
    Scanning(String),
    Content(u8),
    Idle,
}

fn activity(s: &StatusResponse) -> Activity {
    let scanning: Vec<&str> = s.volumes.iter().filter(|v| v.state == VolumeState::Scanning).map(|v| v.root.as_str()).collect();
    if !scanning.is_empty() {
        return Activity::Scanning(scanning.join(", "));
    }
    match &s.content {
        Some(c) if !c.ready => Activity::Content(content_percent(c)),
        _ => Activity::Idle,
    }
}

impl App {
    pub(super) fn status_bar(&mut self, ui: &mut egui::Ui) {
        let p = theme::palette(ui.ctx());
        ui.horizontal(|ui| {
            ui.label(RichText::new(&self.count_text).color(p.text2));
            ui.label(RichText::new(&self.time_text).color(p.text3).font(theme::data_font(11.5)));
            let n = self.results.selected.len();
            if n > 1 {
                ui.label(RichText::new(format!("· {} selecionados", format::count(n))).color(p.text3));
            }
            if self.content_partial() {
                ui.label(RichText::new("· resultados parciais").color(p.warn))
                    .on_hover_text("O índice de conteúdo ainda não terminou: arquivos não indexados ficam de fora.\nEscolha uma pasta em \"Em:\" para buscar em tudo agora.");
            }
            ui.with_layout(Layout::right_to_left(Align::Center), |ui| self.activity_item(ui));
        });
    }

    fn activity_item(&mut self, ui: &mut egui::Ui) {
        let p = theme::palette(ui.ctx());
        let Some(s) = &self.status else {
            if matches!(self.empty, Empty::ServiceDown) {
                ui.label(RichText::new("● serviço parado").color(p.danger));
            }
            return;
        };
        let not_elevated = !s.elevated && !s.volumes.is_empty();
        let act = activity(s);
        // Da direita para a esquerda: o botão é o próprio item; spinner/barra ao lado.
        let (text, color) = match &act {
            Activity::Scanning(roots) => (format!("Indexando {roots}…"), p.text2),
            Activity::Content(pct) => (format!("Conteúdo {pct}%"), p.text2),
            Activity::Idle => ("● Índice em dia".to_string(), p.ok),
        };
        let resp = ui.add(egui::Button::new(RichText::new(text).color(color).small()).frame(false)).on_hover_text("Detalhes do índice");
        match act {
            Activity::Scanning(_) => {
                ui.add(egui::Spinner::new().size(11.0).color(p.accent));
            }
            Activity::Content(pct) => {
                let bar = egui::ProgressBar::new(f32::from(pct) / 100.0).desired_width(PROGRESS_W).desired_height(4.0).fill(p.accent);
                ui.add(bar);
            }
            Activity::Idle => {}
        }
        if not_elevated {
            ui.label(RichText::new(theme::icon::WARN).font(theme::icon_font(12.0)).color(p.warn))
                .on_hover_text("Serviço sem privilégio de administrador: usando varredura lenta em vez da MFT. Clique em \"Detalhes do índice\" para corrigir.");
        }
        let mut fix = false;
        egui::Popup::menu(&resp).width(460.0).show(|ui| fix = self.index_details(ui));
        if fix {
            egui::Popup::close_all(ui.ctx());
            self.install_service();
        }
    }

    /// Popover do item de atividade; devolve se pediram para corrigir o serviço.
    fn index_details(&self, ui: &mut egui::Ui) -> bool {
        let p = theme::palette(ui.ctx());
        let Some(s) = &self.status else { return false };
        ui.label(RichText::new("Índice").font(theme::semibold(13.0)));
        ui.add_space(4.0);
        settings::volume_grid(ui, s);
        if let Some(c) = &s.content {
            ui.add_space(8.0);
            ui.label(RichText::new("Conteúdo dos arquivos").font(theme::semibold(13.0)));
            let text = if c.ready {
                format!("Pronto · {} arquivos · {} em disco", format::count(c.indexed as usize), format::size(c.bytes_on_disk))
            } else {
                format!(
                    "{}% · {} indexados, {} na fila · {} em disco",
                    content_percent(c),
                    format::count(c.indexed as usize),
                    format::count(c.pending as usize),
                    format::size(c.bytes_on_disk)
                )
            };
            ui.label(RichText::new(text).color(p.text2));
        }
        if !s.elevated && !s.volumes.is_empty() {
            ui.add_space(8.0);
            ui.label(RichText::new("O serviço está sem privilégio de administrador e usa varredura (mais lenta) em vez da MFT.").color(p.warn));
            return ui.button("Corrigir").clicked();
        }
        false
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn content(indexed: u64, pending: u64) -> ContentStatus {
        ContentStatus { indexed, pending, bytes_on_disk: 0, ready: pending == 0 }
    }

    #[test]
    fn content_percent_rounds_down_and_handles_empty() {
        assert_eq!(content_percent(&content(0, 0)), 100);
        assert_eq!(content_percent(&content(62, 38)), 62);
        assert_eq!(content_percent(&content(1, 2)), 33);
        assert_eq!(content_percent(&content(0, 5)), 0);
    }
}
