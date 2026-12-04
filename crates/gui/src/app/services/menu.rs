//! Menu de contexto da aba Serviços. Só desenha e devolve a escolha; quem aplica é `services.rs`.

use buscaultra_sys::services::{Service, ServiceAction, ServiceState, StartType};
use eframe::egui::{self, RichText};

use crate::theme;
use crate::widgets::menu_item as item;

const MENU_W: f32 = 240.0;

/// Tipos de início oferecidos, na ordem do menu.
pub const START_CHOICES: [(StartType, &str); 4] = [
    (StartType::Automatic, "Automático"),
    (StartType::AutomaticDelayed, "Automático (atrasado)"),
    (StartType::Manual, "Manual"),
    (StartType::Disabled, "Desativado"),
];

/// Escolha do menu ou da barra.
pub enum Pick {
    /// Ação sobre um serviço; `display` é o nome mostrado no aviso.
    Act { name: String, display: String, action: ServiceAction },
    /// Mostra o processo que hospeda o serviço, na aba Processos.
    GoToProcess(u32),
    /// Abre Serviços do Windows (services.msc).
    OpenMsc,
    /// Reabre o BuscaUltra como administrador.
    Elevate,
}

/// Itens do menu para o serviço selecionado.
pub fn draw(ui: &mut egui::Ui, service: &Service, pick: &mut Option<Pick>) {
    let p = theme::palette(ui.ctx());
    ui.set_width(MENU_W);
    let running = matches!(service.state, ServiceState::Running);
    let act = |action| Pick::Act { name: service.name.clone(), display: service.display_name.clone(), action };
    if !running && item(ui, "Iniciar", "") {
        *pick = Some(act(ServiceAction::Start));
    }
    if running && item(ui, RichText::new("Parar").color(p.danger), "") {
        *pick = Some(act(ServiceAction::Stop));
    }
    if running && item(ui, "Reiniciar", "") {
        *pick = Some(act(ServiceAction::Restart));
    }
    ui.separator();
    ui.menu_button("Tipo de início", |ui| {
        for (start, label) in START_CHOICES {
            if item(ui, label, "") {
                *pick = Some(act(ServiceAction::SetStartType(start)));
            }
        }
    });
    ui.separator();
    if service.pid != 0 && item(ui, "Ir para o processo", "") {
        *pick = Some(Pick::GoToProcess(service.pid));
    }
}
