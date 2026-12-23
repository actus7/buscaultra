//! Diálogo "Quem está usando": processos que seguram um arquivo ou pasta, com Encerrar e
//! Reiniciar o Explorer. A varredura e as ações rodam em threads; o resultado volta pelo canal.
//! A subjanela e a tabela ficam em `filelock/view.rs`.

use std::collections::HashMap;
use std::path::PathBuf;
use std::sync::mpsc::{self, Receiver, Sender};
use std::sync::Arc;

use buscaultra_sys::actions;
use buscaultra_sys::error::SysError;
use buscaultra_sys::filelock::{self, Holder, Report};
use buscaultra_view::action_text::action_error;
use buscaultra_view::sort::SortSpec;
use eframe::egui;

use crate::app::processes::commands::Verb;
use crate::app::processes::dialog;
use crate::app::processes::state::Confirm;
use crate::shell;
use crate::table::TableState;
use menu::LockAct;
use order::holder_order;

mod menu;
mod order;
mod view;

const EXPLORER: &str = "explorer.exe";

/// Resultado vindo de uma thread de trabalho.
enum Msg {
    /// Varredura de um caminho (descartada se o diálogo já mudou de caminho).
    Scanned(PathBuf, Result<Report, SysError>),
    /// Ação concluída: texto de sucesso (se deu certo) ou o erro.
    Acted(Result<&'static str, SysError>),
}

pub struct FileLock {
    target: Option<PathBuf>,
    report: Option<Arc<Report>>,
    scanning: bool,
    /// Último aviso e se é erro.
    notice: Option<(String, bool)>,
    /// A última ação falhou por falta de administrador: oferece reabrir elevado.
    needs_admin: bool,
    /// Índice em `report.holders` do processo selecionado (não da linha: a ordem muda).
    selected: Option<usize>,
    /// Processo aguardando confirmação antes de encerrar.
    pending_end: Option<Holder>,
    /// Nome do processo pedido por "Mostrar processo", entregue a quem chama `show`.
    jump: Option<String>,
    table: TableState,
    /// Colunas ordenadas, em ordem de prioridade (clicar cicla a coluna).
    sort: SortSpec<&'static str>,
    /// Índices de `report.holders` na ordem exibida; refeitos só com relatório ou ordem novos.
    order: Arc<[usize]>,
    widths: HashMap<String, f32>,
    tx: Sender<Msg>,
    rx: Receiver<Msg>,
}

impl Default for FileLock {
    fn default() -> Self {
        let (tx, rx) = mpsc::channel();
        Self {
            target: None,
            report: None,
            scanning: false,
            notice: None,
            needs_admin: false,
            selected: None,
            pending_end: None,
            jump: None,
            table: TableState::default(),
            sort: SortSpec::default(),
            order: Arc::from(Vec::new()),
            widths: HashMap::new(),
            tx,
            rx,
        }
    }
}

/// Nome do processo; sem nome (o Restart Manager às vezes não dá), o PID.
fn display_name(holder: &Holder) -> String {
    if holder.name.is_empty() {
        format!("Processo {}", holder.pid)
    } else {
        holder.name.clone()
    }
}

/// Aspas para um argumento do Windows. Barras finais dobradas, senão `\"` vira aspa literal.
fn quote_arg(path: &str) -> String {
    let trailing = path.len() - path.trim_end_matches('\\').len();
    format!("\"{path}{}\"", "\\".repeat(trailing))
}

impl FileLock {
    /// Processo selecionado na tabela (cópia, para o rodapé e o botão Encerrar).
    fn selected_holder(&self) -> Option<Holder> {
        self.selected.and_then(|i| self.report.as_ref()?.holders.get(i).cloned())
    }

    /// Abre o diálogo para `path` e começa a varredura.
    pub fn open(&mut self, ctx: &egui::Context, path: PathBuf) {
        self.target = Some(path);
        self.selected = None;
        self.notice = None;
        self.needs_admin = false;
        self.start_scan(ctx);
    }

    /// Aplica o que as threads devolveram. Ação concluída refaz a varredura (a lista mudou).
    fn drain(&mut self, ctx: &egui::Context) {
        while let Ok(msg) = self.rx.try_recv() {
            match msg {
                Msg::Scanned(path, result) if self.target.as_ref() == Some(&path) => {
                    self.scanned(result)
                }
                Msg::Scanned(..) => {}
                Msg::Acted(Ok(text)) => {
                    self.notice = Some((text.to_owned(), false));
                    self.selected = None;
                    self.start_scan(ctx);
                }
                Msg::Acted(Err(e)) => {
                    self.needs_admin = e == SysError::AccessDenied;
                    self.notice = Some((action_error(e), true));
                }
            }
        }
    }

    fn scanned(&mut self, result: Result<Report, SysError>) {
        self.scanning = false;
        match result {
            Ok(report) => self.report = Some(Arc::new(report)),
            Err(e) => {
                self.report = None;
                self.notice = Some((action_error(e), true));
            }
        }
        self.reorder();
    }

    /// Refaz a ordem exibida. Chamada só quando o relatório ou as colunas mudam.
    fn reorder(&mut self) {
        let holders: &[Holder] = self.report.as_ref().map_or(&[], |r| r.holders.as_slice());
        self.order = holder_order(holders, &self.sort);
    }

    fn start_scan(&mut self, ctx: &egui::Context) {
        let Some(path) = self.target.clone() else {
            return;
        };
        self.scanning = true;
        self.report = None;
        self.reorder();
        let (tx, ctx) = (self.tx.clone(), ctx.clone());
        std::thread::spawn(move || {
            let result = filelock::who_uses(&path);
            let _ = tx.send(Msg::Scanned(path, result));
            ctx.request_repaint();
        });
    }

    /// Encerra o processo selecionado numa thread e refaz a varredura quando termina.
    fn end_selected(&mut self, ctx: &egui::Context, holder: Holder) {
        let (tx, ctx) = (self.tx.clone(), ctx.clone());
        std::thread::spawn(move || {
            let result = actions::terminate(holder.key()).map(|()| "Processo encerrado");
            let _ = tx.send(Msg::Acted(result));
            ctx.request_repaint();
        });
    }

    fn restart_explorer(&self, ctx: &egui::Context) {
        let (tx, ctx) = (self.tx.clone(), ctx.clone());
        std::thread::spawn(move || {
            let result = actions::restart_explorer().map(|()| "Explorer reiniciado");
            let _ = tx.send(Msg::Acted(result));
            ctx.request_repaint();
        });
    }

    /// Executa a ação do menu sobre o processo escolhido.
    fn apply(&mut self, ctx: &egui::Context, act: LockAct, holder: Holder) {
        match act {
            LockAct::Show => self.jump = Some(holder.name),
            LockAct::End => self.pending_end = Some(holder),
            LockAct::CopyPath => {
                if let Some(path) = &holder.image_path {
                    ctx.copy_text(path.display().to_string());
                }
            }
        }
    }

    /// Encerrar pede confirmação, com o mesmo diálogo da aba Processos.
    fn confirm_end(&mut self, ctx: &egui::Context) {
        let Some(holder) = self.pending_end.take() else {
            return;
        };
        let confirm = Confirm {
            verb: Verb::Terminate,
            keys: vec![holder.key()],
        };
        match dialog::confirm(ctx, &confirm) {
            Some(true) => self.end_selected(ctx, holder),
            Some(false) => {}
            None => self.pending_end = Some(holder),
        }
    }

    fn reopen_elevated(&mut self, ctx: &egui::Context) {
        let Some(path) = self.target.as_ref() else {
            return;
        };
        let args = format!(
            "--takeover --who {}",
            quote_arg(&path.display().to_string())
        );
        match shell::relaunch_elevated(&args) {
            Ok(()) => ctx.send_viewport_cmd(egui::ViewportCommand::Close),
            Err(e) => {
                self.notice = Some((
                    format!("Permissão de administrador não concedida ({e})"),
                    true,
                ))
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use buscaultra_sys::filelock::Detection;

    fn holder(name: &str) -> Holder {
        Holder {
            pid: 42,
            birth: 1,
            name: name.into(),
            image_path: None,
            via: Detection::RestartManager,
        }
    }

    #[test]
    fn nameless_holder_is_shown_by_pid() {
        assert_eq!(display_name(&holder("")), "Processo 42");
        assert_eq!(display_name(&holder("Editor.exe")), "Editor.exe");
    }

    #[test]
    fn quote_arg_keeps_trailing_backslash_of_a_drive_root() {
        assert_eq!(quote_arg(r"E:\projetos"), r#""E:\projetos""#);
        assert_eq!(quote_arg(r"E:\"), r#""E:\\""#);
    }
}
