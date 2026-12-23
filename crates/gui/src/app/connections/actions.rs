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
use crate::widgets::{confirm_modal, primary_button, secondary_button, sheet, Ask, Sheet};

/// Largura do aviso de conexões.
const NOTICE_W: f32 = 420.0;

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
            confirm_modal(ctx, &Ask { id: "conexoes-encerrar", title: "Encerrar conexão", text: &text, ok: "Encerrar" })
                .map(|yes| if yes { Answer::Confirm } else { Answer::Dismiss })
        }
        Dialog::Notice { text, elevate } => notice(ctx, text, *elevate),
    }
}

fn remote_text(conn: &Connection) -> String {
    conn.remote.map_or_else(|| "—".to_owned(), |r| r.to_string())
}

/// Aviso com a causa; "Reabrir como administrador" quando `elevate`. Esc e ✕ fecham.
fn notice(ctx: &egui::Context, text: &str, elevate: bool) -> Option<Answer> {
    let p = theme::palette(ctx);
    let mut answer = None;
    let s = Sheet { icon: Some(theme::icon::WARN), ..Sheet::new("conexoes-aviso", "Aviso", NOTICE_W) };
    let mut footer = |ui: &mut egui::Ui| {
        if secondary_button(ui, "Fechar") {
            answer = Some(Answer::Dismiss);
        }
        if elevate && primary_button(ui, "Reabrir como administrador", false, true, "") {
            answer = Some(Answer::Elevate);
        }
    };
    let closed = sheet(ctx, &s, |ui| { ui.label(RichText::new(text).color(p.text2)); }, Some(&mut footer));
    answer.or(closed.then_some(Answer::Dismiss))
}
