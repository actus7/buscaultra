//! Aba Sistema das Configurações: serviço privilegiado, Gerenciador de Tarefas,
//! sensores. Esqueleto: cada time preenche o seu bloco (ver .ref/onda5-contrato.md).

use eframe::egui::{self, RichText};

use super::App;
use crate::theme;

impl App {
    pub(super) fn system_tab(&mut self, ui: &mut egui::Ui) {
        let p = theme::palette(ui.ctx());
        ui.heading("Sistema");
        ui.add_space(8.0);
        super::settings_system_taskmgr::section(ui);
        ui.add_space(8.0);
        ui.label(RichText::new("Em implementação.").color(p.text3));
    }
}
