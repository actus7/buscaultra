//! Blocos "Gerenciador de Tarefas" e "Início" da aba Sistema: substituir o Gerenciador
//! e iniciar como administrador. Tudo passa pelo serviço e roda em threads de fundo;
//! a interface só lê o quadro compartilhado a cada quadro.

use std::thread;

use buscaultra_core::privileged::TaskManagerState;
use buscaultra_core::protocol::{Request, Response};
use eframe::egui::{self, RichText};

use super::settings::widgets::{field, group, switch};
use super::settings_system::update;
use crate::service::Service;
use crate::theme;

/// Último resultado conhecido. Cópia barata, lida a cada quadro.
#[derive(Clone, Default)]
struct Board {
    loaded: bool,
    /// Já houve resposta (ou falha) do serviço; evita "Lendo..." para sempre.
    checked: bool,
    taskmgr: Option<TaskManagerState>,
    admin: Option<bool>,
    busy: bool,
    error: Option<String>,
}

type Shared = super::settings_system::Shared<Board>;

const BOARD_NAME: &str = "buscaultra.sistema.gerenciador";

pub(super) fn section(ui: &mut egui::Ui) {
    let shared: Shared = super::settings_system::shared_state(ui, BOARD_NAME);
    let board = super::settings_system::read_state(&shared);
    if !board.loaded {
        update(&shared, |b| b.loaded = true);
        refresh(shared.clone(), ui.ctx().clone());
    }
    group(ui, "Gerenciador de Tarefas", |ui| replace_taskmgr(ui, &shared, &board));
    ui.add_space(4.0);
    group(ui, "Início", |ui| admin_startup(ui, &shared, &board));
    if let Some(error) = &board.error {
        let p = theme::palette(ui.ctx());
        ui.label(RichText::new(error).color(p.danger));
    }
    ui.add_space(8.0);
}

fn replace_taskmgr(ui: &mut egui::Ui, shared: &Shared, board: &Board) {
    let p = theme::palette(ui.ctx());
    let hint = "Ao abrir o Gerenciador de Tarefas, o BuscaUltra abre na aba Processos. Desligar restaura o Gerenciador.";
    let Some(state) = board.taskmgr else {
        let (text, color) = if board.checked {
            ("Serviço indisponível no momento.", p.danger)
        } else {
            ("Lendo o estado do serviço…", p.text3)
        };
        field(ui, "Substituir o Gerenciador de Tarefas", hint, |ui| {
            ui.label(RichText::new(text).color(color));
        });
        return;
    };
    let foreign = state == TaskManagerState::Foreign;
    let hint = if foreign { "Outro programa já usa esta substituição; o BuscaUltra não a altera." } else { hint };
    let mut on = state == TaskManagerState::Replaced;
    let enabled = !board.busy && !foreign;
    let mut changed = false;
    field(ui, "Substituir o Gerenciador de Tarefas", hint, |ui| {
        ui.add_enabled_ui(enabled, |ui| changed = switch(ui, &mut on));
    });
    if changed {
        let req = if on { Request::TaskManagerEnable } else { Request::TaskManagerDisable };
        act(shared.clone(), ui.ctx().clone(), req);
    }
}

fn admin_startup(ui: &mut egui::Ui, shared: &Shared, board: &Board) {
    let hint = "Cria uma tarefa do Agendador que abre o BuscaUltra como administrador, sem o aviso do UAC. Só você liga ou desliga.";
    let Some(mut on) = board.admin else {
        field(ui, "Iniciar como administrador sem UAC", hint, |ui| {
            ui.label(RichText::new("—").color(theme::palette(ui.ctx()).text3));
        });
        return;
    };
    let mut changed = false;
    field(ui, "Iniciar como administrador sem UAC", hint, |ui| {
        ui.add_enabled_ui(!board.busy, |ui| changed = switch(ui, &mut on));
    });
    if changed {
        let req = if on { Request::AdminStartupEnable } else { Request::AdminStartupDisable };
        act(shared.clone(), ui.ctx().clone(), req);
    }
}

/// Lê o estado no serviço, em segundo plano.
fn refresh(shared: Shared, ctx: egui::Context) {
    thread::spawn(move || {
        let taskmgr = match Service::default().call(Request::TaskManagerStatus) {
            Ok(Response::TaskManager(status)) => Some(status.state),
            _ => None,
        };
        let admin = match Service::default().call(Request::AdminStartupStatus) {
            Ok(Response::AdminStartup(status)) => Some(status.enabled),
            _ => None,
        };
        update(&shared, |b| {
            b.checked = true;
            b.taskmgr = taskmgr;
            b.admin = admin;
        });
        ctx.request_repaint();
    });
}

/// Envia uma ação ao serviço, em segundo plano, e relê o estado ao terminar.
fn act(shared: Shared, ctx: egui::Context, req: Request) {
    update(&shared, |b| {
        b.busy = true;
        b.error = None;
    });
    thread::spawn(move || {
        let outcome = Service::default().call_action(req);
        update(&shared, |b| {
            b.busy = false;
            b.error = outcome.err().map(|e| e.detail);
        });
        refresh(shared, ctx);
    });
}
