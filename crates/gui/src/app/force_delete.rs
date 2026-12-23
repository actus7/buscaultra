//! Exclusão forçada: o diálogo "Não foi possível excluir" aparece quando o item está em uso ou
//! sem permissão. Lista quem o segura (mesma descoberta do "Quem está usando") e oferece a
//! exclusão permanente pelo serviço SYSTEM, com ou sem encerrar os processos donos.
//! Varredura e pedido rodam em threads; o resultado volta pelo canal.

use std::path::Path;
use std::sync::mpsc::{self, Receiver, Sender};

use buscaultra_core::privileged::{ActionError, ActionErrorKind};
use buscaultra_core::protocol::{ForceOutcome, ForceResult, Request, Response};
use buscaultra_sys::filelock::{self, Holder};
use eframe::egui::{self, RichText};

use super::App;
use crate::actions::Outcome;
use crate::service::Service;
use crate::theme::{self, icon};
use crate::widgets::{primary_button, secondary_button, sheet, Sheet};

const WIDTH: f32 = 460.0;

/// Resultado vindo de uma thread de trabalho.
enum Msg {
    /// Processos que seguram os caminhos (descartado se o diálogo já mudou de caminhos).
    Holders(Vec<String>, Vec<Holder>),
    /// Pedido ao serviço concluído: caminhos, se encerrou processos, e a resposta.
    Done(Vec<String>, Result<Vec<ForceOutcome>, ActionError>),
}

/// Escolha do usuário no rodapé.
#[derive(Clone, Copy, PartialEq, Eq)]
enum Choice {
    Force,
    ForceAndKill,
    Cancel,
}

pub struct ForceDelete {
    pending: Option<Pending>,
    tx: Sender<Msg>,
    rx: Receiver<Msg>,
}

struct Pending {
    paths: Vec<String>,
    message: String,
    /// `None` enquanto a varredura roda.
    holders: Option<Vec<Holder>>,
    busy: bool,
    /// Último erro do serviço (o diálogo continua aberto para nova tentativa).
    notice: Option<String>,
}

impl Default for ForceDelete {
    fn default() -> Self {
        let (tx, rx) = mpsc::channel();
        Self { pending: None, tx, rx }
    }
}

/// Texto do resultado: quantos saíram, quantos ficaram para o reinício e o motivo dos demais.
pub fn summarize(results: &[ForceOutcome]) -> String {
    let count = |want: fn(&ForceResult) -> bool| results.iter().filter(|o| want(&o.result)).count();
    let removed = count(|r| matches!(r, ForceResult::Removed));
    let reboot = count(|r| matches!(r, ForceResult::AtReboot));
    let mut text = format!("Excluído à força: {removed}");
    if reboot > 0 {
        text.push_str(&format!(" · ao reiniciar: {reboot}"));
    }
    let blocked = results.iter().find_map(|o| match &o.result {
        ForceResult::Refused { reason } | ForceResult::Failed { reason } => Some(reason.as_str()),
        _ => None,
    });
    if let Some(reason) = blocked {
        let n = count(|r| matches!(r, ForceResult::Refused { .. } | ForceResult::Failed { .. }));
        text.push_str(&format!(" · não excluídos: {n} ({reason})"));
    }
    text
}

/// Processos que seguram algum dos caminhos, sem repetir o mesmo processo.
fn holders_of(paths: &[String]) -> Vec<Holder> {
    let mut all: Vec<Holder> = Vec::new();
    for path in paths {
        let Ok(report) = filelock::who_uses(Path::new(path)) else {
            continue;
        };
        for holder in report.holders {
            if !all.iter().any(|h| h.pid == holder.pid && h.birth == holder.birth) {
                all.push(holder);
            }
        }
    }
    all
}

fn display_name(holder: &Holder) -> String {
    if holder.name.is_empty() {
        format!("Processo {}", holder.pid)
    } else {
        holder.name.clone()
    }
}

impl App {
    /// Abre o diálogo para os caminhos que a exclusão recusou por uso, e começa a varredura.
    pub(super) fn offer_force(&mut self, paths: Vec<String>, message: String) {
        if paths.is_empty() {
            return self.toast_error(message);
        }
        self.force.pending = Some(Pending { paths: paths.clone(), message, holders: None, busy: false, notice: None });
        let (tx, ctx) = (self.force.tx.clone(), self.ctx.clone());
        std::thread::spawn(move || {
            let holders = holders_of(&paths);
            let _ = tx.send(Msg::Holders(paths, holders));
            ctx.request_repaint();
        });
    }

    /// Pede ao serviço a exclusão forçada (numa thread). `kill` encerra os donos antes.
    fn force_paths(&mut self, kill: bool) {
        let Some(pending) = self.force.pending.as_mut() else {
            return;
        };
        if pending.busy {
            return;
        }
        pending.busy = true;
        pending.notice = None;
        let paths = pending.paths.clone();
        let (tx, ctx) = (self.force.tx.clone(), self.ctx.clone());
        std::thread::spawn(move || {
            let request = Request::ForceDelete { paths: paths.clone(), kill };
            let reply = Service::default().call_action_reply(request).and_then(|r| match r {
                Response::ForceDeleted { results } => Ok(results),
                _ => Err(ActionError::new(ActionErrorKind::Failed, "resposta inesperada do serviço")),
            });
            let _ = tx.send(Msg::Done(paths, reply));
            ctx.request_repaint();
        });
    }

    /// Aplica o que as threads devolveram (só o que ainda diz respeito ao diálogo aberto).
    fn drain_force(&mut self) {
        while let Ok(msg) = self.force.rx.try_recv() {
            let Some(pending) = self.force.pending.as_mut() else {
                continue;
            };
            match msg {
                Msg::Holders(paths, holders) if paths == pending.paths => pending.holders = Some(holders),
                Msg::Holders(..) => {}
                Msg::Done(paths, Ok(results)) if paths == pending.paths => {
                    self.force.pending = None;
                    self.on_outcome(Outcome::Refresh(summarize(&results)));
                }
                Msg::Done(paths, Err(error)) if paths == pending.paths => {
                    pending.busy = false;
                    pending.notice = Some(error.detail);
                }
                Msg::Done(..) => {}
            }
        }
    }

    /// Desenha o diálogo quando há caminhos pendentes. Chamado a cada quadro.
    pub(super) fn show_force(&mut self, ctx: &egui::Context) {
        self.drain_force();
        let Some(pending) = self.force.pending.as_ref() else {
            return;
        };
        let subtitle = match pending.paths.len() {
            1 => pending.paths[0].clone(),
            n => format!("{} e mais {} itens", pending.paths[0], n - 1),
        };
        let s = Sheet { icon: Some(icon::WARN), subtitle: Some(&subtitle), ..Sheet::new("force-delete", "Não foi possível excluir", WIDTH) };
        let mut choice = None;
        let enabled = !pending.busy;
        let mut footer = |ui: &mut egui::Ui| {
            if primary_button(ui, "Forçar exclusão", true, enabled, "Aguarde: a operação está em andamento.") {
                choice = Some(Choice::Force);
            }
            if secondary_button(ui, "Encerrar os processos e excluir") {
                choice = Some(Choice::ForceAndKill);
            }
            if secondary_button(ui, "Cancelar") {
                choice = Some(Choice::Cancel);
            }
        };
        let closed = sheet(ctx, &s, |ui| body(ui, pending), Some(&mut footer));
        if closed || choice == Some(Choice::Cancel) {
            self.force.pending = None;
        }
        match choice {
            Some(Choice::Force) => self.force_paths(false),
            Some(Choice::ForceAndKill) => self.force_paths(true),
            _ => {}
        }
    }
}

/// Corpo: a causa, o aviso de exclusão permanente e quem está usando o item.
fn body(ui: &mut egui::Ui, pending: &Pending) {
    let p = theme::palette(ui.ctx());
    ui.label(RichText::new(&pending.message).color(p.text));
    ui.label(
        RichText::new("A exclusão forçada apaga para sempre (não vai para a Lixeira). Programas que usam o item podem perder dados não salvos.")
            .color(p.text2),
    );
    match &pending.holders {
        None => {
            ui.label(RichText::new("Procurando quem está usando…").color(p.text3));
        }
        Some(holders) if holders.is_empty() => {
            ui.label(RichText::new("Nenhum processo identificado. O bloqueio pode ser do sistema ou de permissão.").color(p.text3));
        }
        Some(holders) => {
            for holder in holders {
                let line = format!("{} · PID {}", display_name(holder), holder.pid);
                ui.label(RichText::new(line).color(p.text));
            }
        }
    }
    if let Some(notice) = &pending.notice {
        ui.label(RichText::new(notice).color(p.danger));
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn outcome(result: ForceResult) -> ForceOutcome {
        ForceOutcome { path: r"D:\x".into(), result }
    }

    #[test]
    fn summary_counts_each_outcome_and_names_the_first_block() {
        let text = summarize(&[
            outcome(ForceResult::Removed),
            outcome(ForceResult::AtReboot),
            outcome(ForceResult::Refused { reason: "Arquivo do Windows.".into() }),
        ]);
        assert_eq!(text, "Excluído à força: 1 · ao reiniciar: 1 · não excluídos: 1 (Arquivo do Windows.)");
    }

    #[test]
    fn summary_without_problems_has_no_block_clause() {
        assert_eq!(summarize(&[outcome(ForceResult::Removed)]), "Excluído à força: 1");
    }
}
