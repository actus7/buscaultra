//! Aba Serviços: lista do SCM (thread própria, ver `services/worker.rs`), cabeçalho, barra de
//! ação, tabela com menu e confirmação de parada. Ações exigem administrador: sem ele, avisa e
//! oferece reabrir como administrador.

mod columns;
mod draw;
mod menu;
mod worker;

use std::path::Path;
use std::process::Command;

use buscaultra_sys::services::ServiceAction;
use eframe::egui;

use super::App;
use super::dialogs::Dialog;
use crate::prefs::Tab;
use crate::shell;
use crate::theme::{self, Tone};
use crate::widgets::{Ask, Metric, StateKind, action_bar, confirm_modal, info_modal, page_header, state_view, status_pill};
use menu::{ServiceAct, act_for_id, folder_of, service_actions};
use worker::{Job, Link, Notice};

const NO_LIST: &str = "Não foi possível listar os serviços.";
const NEEDS_ADMIN: &str =
    "Para iniciar, parar ou mudar serviços, reabra o BuscaUltra como administrador.";

impl App {
    pub(super) fn services_view(&mut self, ui: &mut egui::Ui) {
        let ctx = ui.ctx().clone();
        let filter = self.tab_filter(Tab::Servicos).to_owned();
        let row_h = self.prefs.density.row_height();
        let (notices, pick) = worker::with(|link| {
            let mut notices = link.poll();
            link.want_sample(&ctx);
            if !link.loaded || link.rows.is_empty() {
                loading_or_failure(ui, link);
                return (notices, None);
            }
            let bar = self.services_header_and_bar(ui, link);
            if let Some(text) = link.failure.as_deref() {
                status_pill(ui, &format!("Lista incompleta: {text}"), Tone::Danger);
            }
            ui.add_space(theme::space::S2);
            let export = bar == Some(ServiceAct::Export);
            let table = draw::table(
                ui,
                link,
                &mut self.prefs.widths,
                &filter,
                row_h,
                export,
                &mut notices,
            );
            (
                notices,
                bar.filter(|act| *act != ServiceAct::Export).or(table),
            )
        });
        self.show_notices(notices);
        if let Some(act) = pick {
            self.apply_service_pick(&ctx, act);
        }
        if let Some((name, display)) = stop_confirmation(&ctx) {
            self.service_action(&ctx, &name, &display, ServiceAction::Stop);
        }
        properties_modal(&ctx);
    }

    /// Cabeçalho com a contagem e a barra de ação; devolve o botão apertado.
    fn services_header_and_bar(&self, ui: &mut egui::Ui, link: &Link) -> Option<ServiceAct> {
        let c = link.counts;
        let (running, stopped, auto) = (
            c.running.to_string(),
            (c.total - c.running).to_string(),
            c.auto_stopped.to_string(),
        );
        let metrics = [
            Metric {
                title: "Em execução",
                value: &running,
                sub: None,
                tone: Tone::Success,
                spark: None,
            },
            Metric {
                title: "Parados",
                value: &stopped,
                sub: None,
                tone: Tone::Neutral,
                spark: None,
            },
            Metric {
                title: "Automáticos parados",
                value: &auto,
                sub: Some("podem ter falhado"),
                tone: if c.auto_stopped > 0 {
                    Tone::Danger
                } else {
                    Tone::Neutral
                },
                spark: None,
            },
        ];
        let subtitle = format!("{} serviços", c.total);
        page_header(ui, "Serviços", &subtitle, &metrics);
        let (leading, trailing) = service_actions(link.selected_service(), link.elevated, false);
        action_bar(ui, &leading, &trailing).and_then(act_for_id)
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

    fn apply_service_pick(&mut self, ctx: &egui::Context, act: ServiceAct) {
        let Some(service) = worker::with(|link| link.selected_service().cloned()) else {
            return;
        };
        match act {
            ServiceAct::Start => self.service_action(
                ctx,
                &service.name,
                &service.display_name,
                ServiceAction::Start,
            ),
            ServiceAct::Restart => self.service_action(
                ctx,
                &service.name,
                &service.display_name,
                ServiceAction::Restart,
            ),
            ServiceAct::SetStart(start) => {
                self.service_action(
                    ctx,
                    &service.name,
                    &service.display_name,
                    ServiceAction::SetStartType(start),
                );
            }
            ServiceAct::Stop => {
                worker::with(|link| link.confirm_stop = Some((service.name, service.display_name)))
            }
            ServiceAct::GoToProcess => self.show_process(service.pid),
            ServiceAct::Properties => worker::with(|link| link.props = Some(service)),
            ServiceAct::CopyName => ctx.copy_text(service.display_name),
            ServiceAct::OpenFolder => open_folder(self, folder_of(&service).as_deref()),
            ServiceAct::OpenMsc => open_msc(self),
            ServiceAct::Elevate => self.reopen_services_elevated(),
            ServiceAct::Export => {}
        }
    }

    /// Envia a ação para a thread do SCM, depois de conferir o privilégio de administrador.
    fn service_action(
        &mut self,
        ctx: &egui::Context,
        name: &str,
        display: &str,
        action: ServiceAction,
    ) {
        let elevated = worker::with(|link| link.elevated);
        if !elevated {
            self.dialog = Some(Dialog::Admin {
                text: NEEDS_ADMIN.to_owned(),
                args: "--tab servicos",
            });
            return;
        }
        let done = format!("{display}: {}", done_verb(action));
        let job = Job::Control {
            name: name.to_owned(),
            action,
            done,
        };
        worker::with(|link| link.send(job, ctx));
    }

    /// Seleciona o processo do serviço na aba Processos (se ele aparecer na lista atual).
    fn show_process(&mut self, pid: u32) {
        if pid == 0 {
            return;
        }
        if let Some(key) = self
            .processes
            .procs
            .iter()
            .map(|p| p.key)
            .find(|k| k.pid == pid)
        {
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

/// Tela de carregamento ou de falha quando não há lista para mostrar.
fn loading_or_failure(ui: &mut egui::Ui, link: &Link) {
    match (link.loaded, link.failure.as_deref()) {
        (false, _) => state_view(
            ui,
            StateKind::Loading,
            "Serviços",
            "Coletando serviços…",
            None,
        ),
        (true, failure) => state_view(
            ui,
            StateKind::Error,
            NO_LIST,
            failure.unwrap_or_default(),
            None,
        ),
    };
}

/// Pedido de confirmação para parar um serviço. Devolve nome e exibição se confirmado.
fn stop_confirmation(ctx: &egui::Context) -> Option<(String, String)> {
    let (name, display) = worker::with(|link| link.confirm_stop.clone())?;
    let title = format!("Parar “{display}”?");
    let ask = Ask {
        id: "servicos-parar",
        title: &title,
        text: "Programas e serviços que dependem dele podem parar também.",
        ok: "Parar",
    };
    match confirm_modal(ctx, &ask) {
        Some(true) => {
            worker::with(|link| link.confirm_stop = None);
            Some((name, display))
        }
        Some(false) => {
            worker::with(|link| link.confirm_stop = None);
            None
        }
        None => None,
    }
}

/// Painel de propriedades do serviço guardado em `link.props`, só leitura.
fn properties_modal(ctx: &egui::Context) {
    let Some(service) = worker::with(|link| link.props.clone()) else {
        return;
    };
    let pid = if service.pid == 0 { "—".to_owned() } else { service.pid.to_string() };
    let rows = [
        ("Nome de exibição", service.display_name.clone()),
        ("Nome do serviço", service.name.clone()),
        ("Status", columns::state_label(service.state).to_owned()),
        ("Tipo de início", columns::start_label(service.start_type).to_owned()),
        ("Conta", service.account.clone()),
        ("PID", pid),
        ("Executável", service.image_path.clone()),
        ("Descrição", service.description.clone()),
    ];
    if info_modal(ctx, "servicos-propriedades", "Propriedades do serviço", &rows) {
        worker::with(|link| link.props = None);
    }
}

/// Mostra a pasta do executável no Explorer.
fn open_folder(app: &mut App, folder: Option<&str>) {
    let Some(folder) = folder else { return };
    if let Err(e) = Command::new("explorer").arg(Path::new(folder)).spawn() {
        app.toast_error(format!("Não foi possível abrir o Explorer: {e}"));
    }
}

fn open_msc(app: &mut App) {
    if let Err(e) = Command::new("mmc.exe").arg("services.msc").spawn() {
        app.toast_error(format!("Não foi possível abrir Serviços do Windows: {e}"));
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

/// Rodapé da aba: total, em execução e automáticos parados (só depois da primeira amostra).
pub(super) fn footer_facts() -> super::status::FooterFacts {
    worker::with(|link| {
        if !link.loaded {
            return super::status::FooterFacts::default();
        }
        let c = link.counts;
        let failed = (c.auto_stopped > 0).then(|| format!("{} automáticos parados", c.auto_stopped));
        super::status::FooterFacts {
            items: Some(format!("{} serviços · {} em execução", c.total, c.running)),
            extra: failed,
            updated_secs: None,
        }
    })
}
