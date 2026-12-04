//! Menu de contexto da aba Conexões, ações sobre a conexão ou o processo, e diálogos de
//! confirmação e de aviso (com "Reabrir como administrador" quando a ação exige administrador).

use std::collections::HashMap;

use buscaultra_sys::actions;
use buscaultra_sys::connections::{self, Connection, Protocol};
use buscaultra_sys::elevation::is_elevated;
use buscaultra_sys::error::SysError;
use buscaultra_view::action_text::action_error;
use eframe::egui::{self, RichText};

use super::{Owner, Shared, lock};
use crate::app::App;
use crate::app::processes::commands::Verb;
use crate::app::processes::dialog as process_dialog;
use crate::app::processes::state::Confirm;
use crate::prefs::Tab;
use crate::theme;
use crate::widgets::menu_item as item;

const MENU_W: f32 = 270.0;
/// Argumentos da instância elevada: assume a janela e abre direto nesta aba.
const ELEVATED_ARGS: &str = "--takeover --tab conexoes";

/// Estado para o menu: a conexão selecionada e o dono dela, se ainda estiver no roster.
pub(super) struct MenuCtx {
    conn: Option<Connection>,
    owner: Option<Owner>,
}

impl MenuCtx {
    pub(super) fn new(conn: Option<Connection>, owners: &HashMap<u32, Owner>) -> Self {
        let owner = conn.as_ref().and_then(|c| owners.get(&c.pid).cloned());
        Self { conn, owner }
    }
}

/// Escolha do menu.
pub(super) enum Pick {
    GoProcess(String),
    Copy(String),
    CloseConn(Connection),
    Kill(Owner),
}

/// Diálogo aberto sobre a aba.
#[derive(Debug, Clone)]
pub(super) enum Dialog {
    KillProcess(Owner),
    /// Aviso; `elevate` oferece reabrir como administrador.
    Notice {
        text: String,
        elevate: bool,
    },
}

/// Botão escolhido no diálogo.
enum Answer {
    Confirm,
    Elevate,
    Dismiss,
}

pub(super) fn menu(ui: &mut egui::Ui, m: &MenuCtx) -> Option<Pick> {
    let conn = m.conn.as_ref()?;
    ui.set_width(MENU_W);
    let mut pick = None;
    if let Some(owner) = &m.owner {
        if item(ui, "Ir para o processo", "") {
            pick = Some(Pick::GoProcess(owner.name.to_string()));
        }
    }
    if item(ui, "Copiar endereço local", "") {
        pick = Some(Pick::Copy(conn.local.to_string()));
    }
    if let Some(remote) = conn.remote {
        if item(ui, "Copiar endereço remoto", "") {
            pick = Some(Pick::Copy(remote.to_string()));
        }
    }
    ui.separator();
    if conn.protocol == Protocol::Tcp4 && conn.remote.is_some() && item(ui, "Encerrar conexão", "")
    {
        pick = Some(Pick::CloseConn(conn.clone()));
    }
    if let Some(owner) = &m.owner {
        if item(
            ui,
            RichText::new("Encerrar processo").color(theme::palette(ui.ctx()).danger),
            "",
        ) {
            pick = Some(Pick::Kill(owner.clone()));
        }
    }
    pick
}

impl App {
    /// Aplica a escolha do menu.
    pub(super) fn connection_pick(&mut self, ctx: &egui::Context, shared: &Shared, pick: Pick) {
        match pick {
            Pick::GoProcess(name) => {
                self.processes.filter = name;
                self.processes.invalidate();
                self.set_tab(Tab::Processos);
            }
            Pick::Copy(text) => ctx.copy_text(text),
            Pick::CloseConn(conn) => self.close_connection(shared, &conn),
            Pick::Kill(owner) => lock(shared).dialog = Some(Dialog::KillProcess(owner)),
        }
    }

    fn close_connection(&mut self, shared: &Shared, conn: &Connection) {
        match connections::close_tcp(conn) {
            Ok(()) => self.toast("Conexão encerrada"),
            Err(SysError::NotFound) => self.toast("A conexão já foi encerrada"),
            Err(error) => {
                self.action_failed(shared, error, "Encerrar conexões exige administrador.")
            }
        }
    }

    fn kill_process(&mut self, shared: &Shared, owner: &Owner) {
        match actions::terminate(owner.key) {
            Ok(()) => self.toast(format!("{} encerrado", owner.name)),
            Err(error) => {
                self.action_failed(shared, error, "Encerrar processos exige administrador.")
            }
        }
    }

    /// Sem administrador, abre o aviso com a oferta de reabrir; com o resto, mostra o erro na barra.
    fn action_failed(&mut self, shared: &Shared, error: SysError, admin_hint: &str) {
        if error == SysError::AccessDenied && !is_elevated() {
            let text =
                format!("{admin_hint} Reabra o BuscaUltra como administrador para continuar.");
            lock(shared).dialog = Some(Dialog::Notice {
                text,
                elevate: true,
            });
        } else {
            self.toast_error(action_error(error));
        }
    }

    /// Desenha o diálogo aberto e executa a escolha.
    pub(super) fn connection_dialog(&mut self, ctx: &egui::Context, shared: &Shared) {
        let Some(dialog) = lock(shared).dialog.clone() else {
            return;
        };
        let Some(answer) = draw(ctx, &dialog) else {
            return;
        };
        lock(shared).dialog = None;
        match (answer, dialog) {
            (Answer::Confirm, Dialog::KillProcess(owner)) => self.kill_process(shared, &owner),
            (Answer::Elevate, _) => self.relaunch_elevated_connections(),
            (Answer::Confirm | Answer::Dismiss, _) => {}
        }
    }

    /// Reabre o BuscaUltra como administrador nesta aba (a instância nova assume a janela).
    fn relaunch_elevated_connections(&mut self) {
        if crate::shell::relaunch_elevated(ELEVATED_ARGS).is_err() {
            self.toast_error("Permissão de administrador não concedida");
        }
    }
}

/// Diálogo do aviso ou da confirmação. `None` enquanto nenhum botão foi clicado.
fn draw(ctx: &egui::Context, dialog: &Dialog) -> Option<Answer> {
    match dialog {
        // Mesmo diálogo de confirmação da aba Processos (Enter confirma, Esc cancela).
        Dialog::KillProcess(owner) => {
            let confirm = Confirm { verb: Verb::Terminate, keys: vec![owner.key] };
            process_dialog::confirm(ctx, &confirm).map(|yes| if yes { Answer::Confirm } else { Answer::Dismiss })
        }
        Dialog::Notice { text, elevate } => notice(ctx, text, *elevate),
    }
}

/// Janela de aviso, com "Reabrir como administrador" quando `elevate`.
fn notice(ctx: &egui::Context, text: &str, elevate: bool) -> Option<Answer> {
    let p = theme::palette(ctx);
    let mut answer = None;
    egui::Window::new("Aviso")
        .collapsible(false)
        .resizable(false)
        .anchor(egui::Align2::CENTER_CENTER, [0.0, 0.0])
        .show(ctx, |ui| {
            ui.label(RichText::new(text).color(p.text));
            ui.add_space(12.0);
            ui.horizontal(|ui| {
                if elevate && ui.button("Reabrir como administrador").clicked() {
                    answer = Some(Answer::Elevate);
                }
                if ui.button("Fechar").clicked() {
                    answer = Some(Answer::Dismiss);
                }
            });
        });
    answer
}
