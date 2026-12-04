//! Aba Serviços: lista do SCM (thread própria, ver `services/worker.rs`), tabela, menu e ações.
//! Ações exigem administrador: sem ele, avisa e oferece reabrir como administrador.

mod columns;
mod draw;
mod menu;
mod worker;

use std::process::Command;

use buscaultra_sys::services::ServiceAction;
use eframe::egui::{self, RichText};

use super::layout::empty_view;
use super::App;
use super::dialogs::Dialog;
use crate::prefs::Tab;
use crate::theme;
use crate::shell;
use menu::Pick;
use worker::{Job, Notice};

const GLYPH: &str = "\u{E713}";
const NO_LIST: &str = "Não foi possível listar os serviços.";
const NEEDS_ADMIN: &str = "Para iniciar, parar ou mudar serviços, reabra o BuscaUltra como administrador.";

impl App {
    pub(super) fn services_view(&mut self, ui: &mut egui::Ui) {
        let ctx = ui.ctx().clone();
        let filter = self.tab_filter(Tab::Servicos).to_owned();
        let row_h = self.prefs.density.row_height();
        let (notices, pick) = worker::with(|link| {
            let mut notices = link.poll();
            link.want_sample(&ctx);
            let pick = if link.loaded && !link.rows.is_empty() {
                if let Some(text) = link.failure.as_deref() {
                    ui.label(RichText::new(format!("Lista incompleta: {text}")).color(theme::palette(&ctx).danger));
                }
                draw::show(ui, link, &mut self.prefs.widths, &filter, row_h, &mut notices)
            } else {
                let text = match (link.loaded, link.failure.as_deref()) {
                    (false, _) => "Coletando serviços…".to_owned(),
                    (true, None) => NO_LIST.to_owned(),
                    (true, Some(text)) => format!("{NO_LIST} {text}"),
                };
                empty_view(ui, GLYPH, "Serviços", &text, None);
                None
            };
            (notices, pick)
        });
        self.show_notices(notices);
        if let Some(pick) = pick {
            self.apply_service_pick(&ctx, pick);
        }
    }

    fn show_notices(&mut self, notices: Vec<Notice>) {
        for notice in notices {
            if notice.error {
                self.toast_error(notice.text);
            } else {
                self.toast(notice.text);
            }
        }
    }

    fn apply_service_pick(&mut self, ctx: &egui::Context, pick: Pick) {
        match pick {
            Pick::Act { name, display, action } => self.service_action(ctx, name, display, action),
            Pick::GoToProcess(pid) => self.show_process(pid),
            Pick::OpenMsc => {
                if let Err(e) = Command::new("mmc.exe").arg("services.msc").spawn() {
                    self.toast_error(format!("Não foi possível abrir Serviços do Windows: {e}"));
                }
            }
            Pick::Elevate => self.reopen_services_elevated(),
        }
    }

    /// Envia a ação para a thread do SCM, depois de conferir o privilégio de administrador.
    fn service_action(&mut self, ctx: &egui::Context, name: String, display: String, action: ServiceAction) {
        let elevated = worker::with(|link| link.elevated);
        if !elevated {
            self.dialog = Some(Dialog::Admin { text: NEEDS_ADMIN.to_owned(), args: "--tab servicos" });
            return;
        }
        let done = format!("{display}: {}", done_verb(action));
        worker::with(|link| link.send(Job::Control { name, action, done }, ctx));
    }

    /// Seleciona o processo do serviço na aba Processos (se ele aparecer na lista atual).
    fn show_process(&mut self, pid: u32) {
        if let Some(key) = self.processes.procs.iter().map(|p| p.key).find(|k| k.pid == pid) {
            self.processes.selection.only(key);
        }
        self.set_tab(Tab::Processos);
    }

    fn reopen_services_elevated(&mut self) {
        if shell::relaunch_elevated("--tab servicos").is_err() {
            self.toast_error("Permissão de administrador não concedida");
        }
    }
}

/// Aviso de sucesso de cada ação, depois do nome do serviço.
fn done_verb(action: ServiceAction) -> &'static str {
    match action {
        ServiceAction::Start => "iniciado",
        ServiceAction::Stop => "parado",
        ServiceAction::Restart => "reiniciado",
        ServiceAction::SetStartType(_) => "tipo de início alterado",
    }
}
