//! Diálogo "Quem está usando": processos que seguram um arquivo ou pasta, com Encerrar e
//! Reiniciar o Explorer. A varredura e as ações rodam em threads; o resultado volta pelo canal.

use std::collections::HashMap;
use std::path::PathBuf;
use std::sync::mpsc::{self, Receiver, Sender};
use std::sync::Arc;

use buscaultra_sys::actions;
use buscaultra_sys::elevation;
use buscaultra_sys::error::SysError;
use buscaultra_sys::filelock::{self, Holder, Report};
use buscaultra_view::action_text::action_error;
use buscaultra_view::sort::SortSpec;
use eframe::egui::{self, Button, FontId, RichText};

use crate::app::processes::commands::Verb;
use crate::app::processes::dialog;
use crate::app::processes::state::Confirm;
use crate::shell;
use crate::table::{self, Cell, Column, TableConfig, TableEvent, TableSource, TableState};
use crate::theme::{self, Palette};
use menu::{holder_menu, LockAct};
use order::{holder_order, path_text};

mod menu;
mod order;

const TABLE_ID: &str = "quem-usa";
const ROW_H: f32 = 26.0;
const WINDOW_W: f32 = 720.0;
const WINDOW_H: f32 = 430.0;
const TABLE_H: f32 = 200.0;
const BUTTON_H: f32 = 30.0;
const TEXT_SIZE: f32 = 13.0;
const EXPLORER: &str = "explorer.exe";

const COLS: [Column; 3] = [
    Column { key: "name", title: "Processo", default: 220.0, numeric: false, min_w: 0.0, prio: 0 },
    Column { key: "pid", title: "PID", default: 80.0, numeric: true, min_w: 0.0, prio: 0 },
    Column { key: "path", title: "Caminho", default: 360.0, numeric: false, min_w: 0.0, prio: 0 },
];

/// Resultado vindo de uma thread de trabalho.
enum Msg {
    /// Varredura de um caminho (descartada se o diálogo já mudou de caminho).
    Scanned(PathBuf, Result<Report, SysError>),
    /// Ação concluída: texto de sucesso (se deu certo) ou o erro.
    Acted(Result<&'static str, SysError>),
}

pub struct FileLock {
    target: Option<PathBuf>,
    report: Option<Report>,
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

/// Fonte das linhas: os processos do relatório na ordem `order`, com o selecionado.
struct Rows<'a> {
    holders: &'a [Holder],
    order: &'a [usize],
    /// Índice em `holders` do processo selecionado.
    selected: Option<usize>,
}

impl Rows<'_> {
    fn holder(&self, row: usize) -> Option<&Holder> {
        self.holders.get(*self.order.get(row)?)
    }
}

impl TableSource for Rows<'_> {
    fn total(&self) -> usize {
        self.order.len()
    }

    fn loaded(&self, _row: usize) -> bool {
        true
    }

    fn selected(&self, row: usize) -> bool {
        self.selected.is_some() && self.order.get(row) == self.selected.as_ref()
    }

    fn cursor(&self) -> Option<usize> {
        let selected = self.selected?;
        self.order.iter().position(|&i| i == selected)
    }

    fn cell(&self, row: usize, key: &str, p: &Palette) -> Option<Cell> {
        let holder = self.holder(row)?;
        let (text, right, color) = match key {
            "name" => (display_name(holder), false, p.text),
            "pid" => (holder.pid.to_string(), true, p.text2),
            "path" => (path_text(holder), false, p.text2),
            _ => return None,
        };
        let font = FontId::proportional(TEXT_SIZE);
        Some(Cell {
            job: table::simple_job(&text, font, color),
            right,
            lead: None,
        })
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
    /// Abre o diálogo para `path` e começa a varredura.
    pub fn open(&mut self, ctx: &egui::Context, path: PathBuf) {
        self.target = Some(path);
        self.selected = None;
        self.notice = None;
        self.needs_admin = false;
        self.start_scan(ctx);
    }

    /// Desenha o diálogo (se aberto) e recebe os resultados das threads.
    /// Devolve o nome do processo quando o menu pediu "Mostrar processo" (quem chama abre a aba).
    pub fn show(&mut self, ctx: &egui::Context) -> Option<String> {
        self.drain(ctx);
        let path = self.target.clone()?;
        let mut open = true;
        egui::Window::new("Quem está usando")
            .open(&mut open)
            .collapsible(false)
            .resizable(true)
            .default_size([WINDOW_W, WINDOW_H])
            .pivot(egui::Align2::CENTER_CENTER)
            .default_pos(ctx.content_rect().center())
            .show(ctx, |ui| self.body(ui, ctx, &path));
        if !open {
            self.target = None;
        }
        self.jump.take()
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
            Ok(report) => self.report = Some(report),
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

    fn body(&mut self, ui: &mut egui::Ui, ctx: &egui::Context, path: &std::path::Path) {
        let p = theme::palette(ctx);
        ui.label(
            RichText::new(path.display().to_string())
                .font(theme::data_font(12.0))
                .color(p.text2),
        );
        ui.add_space(4.0);
        self.status_line(ui, &p);
        ui.add_space(6.0);
        self.table(ui, ctx);
        ui.add_space(8.0);
        self.actions(ui, ctx, &p);
        self.notice_line(ui, &p);
    }

    fn status_line(&self, ui: &mut egui::Ui, p: &Palette) {
        if self.scanning {
            ui.label(
                RichText::new("Procurando quem está usando… (pode levar alguns segundos)")
                    .color(p.text2),
            );
            return;
        }
        let Some(report) = &self.report else { return };
        let count = report.holders.len();
        if count == 0 && !report.incomplete {
            ui.label(RichText::new("Nenhum processo está usando este caminho.").color(p.text2));
        } else if count > 0 {
            ui.label(
                RichText::new(format!("{count} processo(s) usando este caminho.")).color(p.text),
            );
        }
        if report.incomplete || report.denied > 0 {
            let text = format!(
                "Verificação incompleta: {} processo(s) não puderam ser consultados.",
                report.denied
            );
            ui.label(RichText::new(text).color(p.warn));
        }
        if report.helper_missing {
            ui.label(RichText::new("O helper buscaultra-handles.exe não está instalado: só o Gerenciador de Reinício foi consultado.").color(p.warn));
        }
        if report.truncated {
            ui.label(
                RichText::new("Pasta grande: só os primeiros arquivos foram verificados.")
                    .color(p.warn),
            );
        }
    }

    /// Tabela com menu de contexto. Devolve a ação escolhida no menu, com o processo da linha alvo.
    fn table(&mut self, ui: &mut egui::Ui, ctx: &egui::Context) {
        let holders: &[Holder] = self.report.as_ref().map_or(&[], |r| r.holders.as_slice());
        let cfg = TableConfig {
            id: TABLE_ID,
            cols: &COLS,
            sort: &self.sort,
            row_h: ROW_H,
        };
        let src = Rows {
            holders,
            order: &self.order,
            selected: self.selected,
        };
        let mut target = None;
        // Altura fixa: sem ela a tabela cresce até o fim da janela e empurra os botões para fora.
        let (events, chosen) = ui
            .allocate_ui(egui::vec2(ui.available_width(), TABLE_H), |ui| {
                table::show_with_menu(ui, &mut self.table, &cfg, &src, &mut self.widths, |t| {
                    target = t.rows.first().and_then(|&row| src.order.get(row)).copied();
                    holder_menu(target.and_then(|i| holders.get(i)))
                })
            })
            .inner;
        let target_holder = target.and_then(|i| holders.get(i)).cloned();
        let mut resort = false;
        for event in events {
            match event {
                TableEvent::Pressed { row, .. } => self.selected = self.order.get(row).copied(),
                TableEvent::Sort(key) => {
                    self.sort.cycle(key);
                    resort = true;
                }
                _ => {}
            }
        }
        if resort {
            self.reorder();
        }
        if let (Some(act), Some(holder)) = (chosen, target_holder) {
            self.apply(ctx, act, holder);
        }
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

    fn actions(&mut self, ui: &mut egui::Ui, ctx: &egui::Context, p: &Palette) {
        let holder = self
            .selected
            .and_then(|i| self.report.as_ref()?.holders.get(i).cloned());
        ui.horizontal(|ui| {
            let end = Button::new(RichText::new("Encerrar processo").color(p.on_danger))
                .fill(p.danger)
                .min_size(egui::vec2(150.0, BUTTON_H));
            if ui.add_enabled(holder.is_some(), end).clicked() {
                self.pending_end = holder.clone();
            }
            let is_explorer = holder
                .as_ref()
                .is_some_and(|h| h.name.eq_ignore_ascii_case(EXPLORER));
            if is_explorer
                && ui
                    .add(Button::new("Reiniciar o Explorer").min_size(egui::vec2(160.0, BUTTON_H)))
                    .clicked()
            {
                self.restart_explorer(ctx);
            }
            if ui
                .add(Button::new("Fechar").min_size(egui::vec2(88.0, BUTTON_H)))
                .clicked()
            {
                self.target = None;
            }
        });
        self.confirm_end(ctx);
        if self.needs_admin && !elevation::is_elevated() {
            self.admin_offer(ui, ctx, p);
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

    /// Ação que precisa de administrador: oferece reabrir elevado nesta pasta/arquivo.
    fn admin_offer(&mut self, ui: &mut egui::Ui, ctx: &egui::Context, p: &Palette) {
        ui.add_space(4.0);
        ui.label(RichText::new("Esta ação precisa de administrador.").color(p.warn));
        if ui
            .add(Button::new("Reabrir como administrador").min_size(egui::vec2(200.0, BUTTON_H)))
            .clicked()
        {
            self.reopen_elevated(ctx);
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

    fn notice_line(&self, ui: &mut egui::Ui, p: &Palette) {
        let Some((text, error)) = &self.notice else {
            return;
        };
        let color = if *error { p.danger } else { p.ok };
        ui.label(RichText::new(text.as_str()).color(color));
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
