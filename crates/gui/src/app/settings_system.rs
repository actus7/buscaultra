//! Aba Sistema das Configurações: serviço privilegiado, driver de sensores (PawnIO),
//! Gerenciador de Tarefas e início como administrador. Cada bloco fica no seu módulo
//! e tudo que fala com o serviço roda em threads de fundo; a interface só lê o quadro.

mod pawnio;
mod service;

use std::sync::{Arc, Mutex};

use eframe::egui::{self, Id, RichText};

use super::settings_system_taskmgr;
use super::App;
use crate::theme;

/// Quadro de estado de um bloco: o clone lido a cada quadro e a cópia atualizada pela thread de fundo.
pub(super) type Shared<T> = Arc<Mutex<T>>;

/// Quadro de estado guardado na memória do egui (sobrevive a fechar e reabrir as Configurações).
pub(super) fn shared_state<T: Default + Send + 'static>(ui: &egui::Ui, name: &'static str) -> Shared<T> {
    ui.ctx().data_mut(|d| d.get_temp_mut_or_default::<Shared<T>>(Id::unique(name)).clone())
}

/// Cópia do quadro, sem segurar o bloqueio (um lock envenenado ainda devolve o valor).
pub(super) fn read_state<T: Clone>(shared: &Shared<T>) -> T {
    shared.lock().map_or_else(|poisoned| poisoned.into_inner().clone(), |g| g.clone())
}

/// Altera o quadro sob o bloqueio. Lock envenenado: a alteração é ignorada.
pub(super) fn update<T>(shared: &Shared<T>, f: impl FnOnce(&mut T)) {
    if let Ok(mut value) = shared.lock() {
        f(&mut value);
    }
}

impl App {
    pub(super) fn system_tab(&mut self, ui: &mut egui::Ui) {
        let p = theme::palette(ui.ctx());
        ui.heading("Sistema");
        ui.add_space(4.0);
        ui.label(
            RichText::new("Recursos que precisam do serviço privilegiado ou de administrador. Cada item explica o que faz e mostra o estado atual.")
                .color(p.text2),
        );
        ui.add_space(10.0);
        self.service_group(ui);
        self.pawnio_group(ui);
        settings_system_taskmgr::section(ui);
    }
}
