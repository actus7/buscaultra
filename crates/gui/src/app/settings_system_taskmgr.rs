//! Bloco "Gerenciador de Tarefas" da aba Sistema: substituir o Gerenciador e
//! iniciar como administrador. Tudo passa pelo serviço e roda em threads de
//! fundo; a interface só lê o quadro compartilhado a cada quadro.

use std::sync::{Arc, Mutex};
use std::thread;

use buscaultra_core::privileged::TaskManagerState;
use buscaultra_core::protocol::{Request, Response};
use eframe::egui::{self, Id, RichText};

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

type Shared = Arc<Mutex<Board>>;

const BOARD_ID: &str = "buscaultra.sistema.gerenciador";

pub(super) fn section(ui: &mut egui::Ui) {
    let ctx = ui.ctx().clone();
    let shared = ctx.data_mut(|d| d.get_temp_mut_or_default::<Shared>(Id::unique(BOARD_ID)).clone());
    let board = shared.lock().map(|b| b.clone()).unwrap_or_default();
    if !board.loaded {
        if let Ok(mut b) = shared.lock() {
            b.loaded = true;
        }
        refresh(shared.clone(), ctx.clone());
    }
    let p = theme::palette(&ctx);
    ui.label(RichText::new("Gerenciador de Tarefas").strong().color(p.text));
    ui.add_space(4.0);
    replace_taskmgr(ui, &shared, &board);
    ui.add_space(8.0);
    admin_startup(ui, &shared, &board);
    if let Some(error) = &board.error {
        ui.add_space(6.0);
        ui.label(RichText::new(error).color(p.danger));
    }
}

fn replace_taskmgr(ui: &mut egui::Ui, shared: &Shared, board: &Board) {
    let p = theme::palette(ui.ctx());
    let Some(state) = board.taskmgr else {
        let (text, color) = if board.checked {
            ("Serviço indisponível no momento.", p.danger)
        } else {
            ("Lendo o estado do serviço…", p.text3)
        };
        ui.label(RichText::new(text).color(color));
        return;
    };
    let mut on = state == TaskManagerState::Replaced;
    let foreign = state == TaskManagerState::Foreign;
    let enabled = !board.busy && !foreign;
    let response = ui.add_enabled(enabled, egui::Checkbox::new(&mut on, "Substituir o Gerenciador de Tarefas"));
    if response.changed() {
        let req = if on { Request::TaskManagerEnable } else { Request::TaskManagerDisable };
        act(shared.clone(), ui.ctx().clone(), req);
    }
    if foreign {
        let p = theme::palette(ui.ctx());
        ui.label(
            RichText::new("Outro programa já usa esta substituição; o BuscaUltra não a altera.").color(p.text3),
        );
    }
}

fn admin_startup(ui: &mut egui::Ui, shared: &Shared, board: &Board) {
    let Some(mut on) = board.admin else { return };
    let enabled = !board.busy;
    let response = ui.add_enabled(enabled, egui::Checkbox::new(&mut on, "Iniciar como administrador sem pedir confirmação"));
    if response.changed() {
        let req = if on { Request::AdminStartupEnable } else { Request::AdminStartupDisable };
        act(shared.clone(), ui.ctx().clone(), req);
    }
    let p = theme::palette(ui.ctx());
    ui.label(
        RichText::new("Cria uma tarefa do Agendador que abre o BuscaUltra como administrador, sem o UAC.")
            .color(p.text3),
    );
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
        if let Ok(mut b) = shared.lock() {
            b.checked = true;
            b.taskmgr = taskmgr;
            b.admin = admin;
        }
        ctx.request_repaint();
    });
}

/// Envia uma ação ao serviço, em segundo plano, e relê o estado ao terminar.
fn act(shared: Shared, ctx: egui::Context, req: Request) {
    if let Ok(mut b) = shared.lock() {
        b.busy = true;
        b.error = None;
    }
    thread::spawn(move || {
        let outcome = Service::default().call_action(req);
        if let Ok(mut b) = shared.lock() {
            b.busy = false;
            b.error = outcome.err().map(|e| e.detail);
        }
        refresh(shared, ctx);
    });
}
