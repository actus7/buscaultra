//! Ações da aba Conexões escolhidas no menu de contexto, e diálogos de confirmação e de aviso
//! (com "Reabrir como administrador" quando a ação exige administrador).

use buscaultra_sys::actions;
use buscaultra_sys::connections::{self, Connection};
use buscaultra_sys::elevation::is_elevated;
use buscaultra_sys::error::SysError;
use buscaultra_view::action_text::action_error;
use eframe::egui::{self, RichText};

use super::menu::{row_text, ConnAct, MenuCtx};
use super::{lock, Owner, Shared};
use crate::app::App;
use crate::app::processes::commands::Verb;
use crate::app::processes::dialog as process_dialog;
use crate::app::processes::state::Confirm;
use crate::prefs::Tab;
use crate::theme;

/// Argumentos da instância elevada: assume a janela e abre direto nesta aba.
const ELEVATED_ARGS: &str = "--takeover --tab conexoes";

/// Diálogo aberto sobre a aba.
#[derive(Debug, Clone)]
pub(super) enum Dialog {
    KillProcess(Owner),
    CloseConn(Connection),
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

impl App {
    /// Aplica a ação escolhida no menu da linha `m`.
    pub(super) fn connection_act(&mut self, ctx: &egui::Context, shared: &Shared, act: ConnAct, m: &MenuCtx) {
        let Some(conn) = m.conn.as_ref() else { return };
        match act {
            ConnAct::GoProcess => {
                if let Some(owner) = &m.owner {
                    self.processes.filter = owner.name.to_string();
                    self.processes.invalidate();
                    self.set_tab(Tab::Processos);
                }
            }
            ConnAct::CopyLocal => ctx.copy_text(conn.local.to_string()),
            ConnAct::CopyRemote => {
                if let Some(remote) = conn.remote {
                    ctx.copy_text(remote.to_string());
                }
            }
            ConnAct::CopyRow => ctx.copy_text(row_text(conn, m.owner.as_ref())),
            ConnAct::CloseConn => lock(shared).dialog = Some(Dialog::CloseConn(conn.clone())),
            ConnAct::KillOwner => {
                if let Some(owner) = &m.owner {
                    lock(shared).dialog = Some(Dialog::KillProcess(owner.clone()));
                }
            }
        }
    }

    fn close_connection(&mut self, shared: &Shared, conn: &Connection) {
        match connections::close_tcp(conn) {
            Ok(()) => self.toast("Conexão encerrada"),
            Err(SysError::NotFound) => self.toast("A conexão já foi encerrada"),
            Err(error) => self.action_failed(shared, error, "Encerrar conexões exige administrador."),
        }
    }

    fn kill_process(&mut self, shared: &Shared, owner: &Owner) {
        match actions::terminate(owner.key) {
            Ok(()) => self.toast(format!("{} encerrado", owner.name)),
            Err(error) => self.action_failed(shared, error, "Encerrar processos exige administrador."),
        }
    }

    /// Sem administrador, abre o aviso com a oferta de reabrir; com o resto, mostra o erro na barra.
    fn action_failed(&mut self, shared: &Shared, error: SysError, admin_hint: &str) {
        if error == SysError::AccessDenied && !is_elevated() {
            let text = format!("{admin_hint} Reabra o BuscaUltra como administrador para continuar.");
            lock(shared).dialog = Some(Dialog::Notice { text, elevate: true });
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
            (Answer::Confirm, Dialog::CloseConn(conn)) => self.close_connection(shared, &conn),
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
        Dialog::CloseConn(conn) => {
            let text = format!("Fechar a conexão {} → {}? O programa dono dela pode reconectar.", conn.local, remote_text(conn));
            ask(ctx, "Encerrar conexão", &text, "Encerrar")
        }
        Dialog::Notice { text, elevate } => notice(ctx, text, *elevate),
    }
}

fn remote_text(conn: &Connection) -> String {
    conn.remote.map_or_else(|| "—".to_owned(), |r| r.to_string())
}

/// Janela de confirmação com o verbo da ação no botão. Enter confirma, Esc cancela.
fn ask(ctx: &egui::Context, title: &str, text: &str, ok: &str) -> Option<Answer> {
    let p = theme::palette(ctx);
    let mut answer = None;
    egui::Window::new(title).collapsible(false).resizable(false).anchor(egui::Align2::CENTER_CENTER, [0.0, 0.0]).show(ctx, |ui| {
        let (enter, esc) = ui.input(|i| (i.key_pressed(egui::Key::Enter), i.key_pressed(egui::Key::Escape)));
        ui.label(RichText::new(text).color(p.text));
        ui.add_space(12.0);
        ui.horizontal(|ui| {
            let cancel = ui.button("Cancelar").clicked();
            let go = ui.button(ok).clicked();
            answer = if go || enter {
                Some(Answer::Confirm)
            } else if cancel || esc {
                Some(Answer::Dismiss)
            } else {
                None
            };
        });
    });
    answer
}

/// Janela de aviso, com "Reabrir como administrador" quando `elevate`.
fn notice(ctx: &egui::Context, text: &str, elevate: bool) -> Option<Answer> {
    let p = theme::palette(ctx);
    let mut answer = None;
    egui::Window::new("Aviso").collapsible(false).resizable(false).anchor(egui::Align2::CENTER_CENTER, [0.0, 0.0]).show(ctx, |ui| {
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
